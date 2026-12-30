//! First-run prerequisite and sign-in checks: the same checks, the same
//! sentences and the same help for every frontend, so the first-run page
//! reads the same in a browser tab as it does in the window. Both
//! `src-tauri` and `crates/forager-web` answer their pages from here, as
//! they do for sessions and feedback; only the sign-in orchestration around
//! the checks is still each frontend's own (hivecommons/forager#826).

mod help;

use crate::hive::hivectl::auth::{self, AuthCapabilities, ClaudeState, GitHubStatus};
use crate::hive::hivectl::{download, parse_capabilities};
use crate::host::podman_maps_subordinate_ids;
use crate::state::{CheckResult, SetupPrerequisites};
use crate::Reason;
use help::{podman_install, Help, Link, PodmanInstall, SYSTEM_SCRIPT};
use serde::Serialize;
use std::future::Future;
use std::time::Duration;
use tokio::{process::Command, time::timeout};

pub const GITHUB_FALLBACK: &str =
    "Sign in with the GitHub CLI: gh auth login --web --scopes repo,read:org,workflow";
pub const CLAUDE_FALLBACK: &str =
    "Install Claude Code if needed, then run claude auth login and recheck.";
const INSTALL_HIVECTL: &str = "Install hivectl. Then press Recheck setup.";
const DOWNLOAD_HIVECTL: &str = "Forager downloads hivectl from hive's latest release, checks its signature and puts it in ~/.local/bin.";
/// A sign-in whose step waits for hivectl: the command-line ways are not
/// shown, since hivectl brings the button.
const HIVECTL_FIRST: &str = "Finish the hivectl step first.";

#[derive(Serialize)]
pub struct SetupView {
    #[serde(flatten)]
    pub checks: SetupPrerequisites,
    github_browser_signin: bool,
    claude_browser_signin: bool,
    /// hivectl is not installed and hive's latest release has a signed one.
    hivectl_download: bool,
    help: SetupHelp,
}

/// What helps with each check that fails.
#[derive(Serialize)]
struct SetupHelp {
    container_runtime: Option<Help>,
    hivectl: Option<Help>,
    github_signin: Option<Help>,
    claude_signin: Option<Help>,
}

/// A check's answer and, when it fails, what helps.
#[derive(Debug, PartialEq, Eq)]
struct Step {
    check: CheckResult,
    help: Option<Help>,
}

impl Step {
    fn ready() -> Self {
        Self { check: CheckResult::Ok, help: None }
    }

    fn failing(fix: &str, help: Help) -> Self {
        Self { check: missing(fix), help: Some(help) }
    }
}

/// The public client ID of hive's own GitHub login (`DefaultOAuthClientID` in
/// hivecommons/hive `src/pkg/config/forge_config.go`), which hive dashboards
/// already use for device sign-in. It is not a secret.
pub const DEFAULT_GITHUB_CLIENT_ID: &str = "Ov23ligE2p0gjXg6xAUf";

/// The GitHub OAuth client ID for browser sign-in: `FORAGER_GITHUB_CLIENT_ID`
/// at launch, then at build time, then hive's own login.
pub fn github_client_id() -> String {
    client_id_from(
        std::env::var("FORAGER_GITHUB_CLIENT_ID").ok(),
        option_env!("FORAGER_GITHUB_CLIENT_ID"),
    )
}

fn client_id_from(launch: Option<String>, build: Option<&str>) -> String {
    launch
        .filter(|id| !id.trim().is_empty())
        .or_else(|| build.map(str::to_owned).filter(|id| !id.trim().is_empty()))
        .unwrap_or_else(|| DEFAULT_GITHUB_CLIENT_ID.to_owned())
}

pub async fn run_setup_checks_with(hivectl_path: Option<&str>) -> SetupView {
    let (caps, runtime, mut hivectl, github, claude) = tokio::join!(
        AuthCapabilities::detect_with(hivectl_path),
        check_container_runtime(),
        check_hivectl(hivectl_path),
        auth::github_status(),
        check_claude_code_signin(hivectl_path),
    );
    let github_browser_signin = caps.supports("github.sign_in_stdin");
    let claude_browser_signin = caps.supports("ai_login.claude");
    let hivectl_ready = hivectl.check == CheckResult::Ok;
    // A hivectl that is only too old is the contributor's to update.
    let hivectl_download = hivectl.check == missing(INSTALL_HIVECTL) && download::is_offered().await;
    if hivectl_download {
        hivectl = Step::failing(
            DOWNLOAD_HIVECTL,
            Help { todo: "install hivectl", link: Some(Link::HivectlYourself), ..Help::default() },
        );
    }
    let github = github_step(github, hivectl_ready, github_browser_signin);
    let claude = if claude {
        Step::ready()
    } else {
        // Only hivectl's answer is needed when it has the browser sign-in:
        // then it found Claude Code.
        let place = if claude_browser_signin || !hivectl_ready {
            Place::OnPath
        } else {
            place_of("claude").await
        };
        claude_step(place, hivectl_ready, claude_browser_signin)
    };

    SetupView {
        checks: SetupPrerequisites {
            container_runtime: runtime.check,
            hivectl: hivectl.check,
            github_signin: github.check,
            claude_signin: claude.check,
        },
        github_browser_signin,
        claude_browser_signin,
        hivectl_download,
        help: SetupHelp {
            container_runtime: runtime.help,
            hivectl: hivectl.help,
            github_signin: github.help,
            claude_signin: claude.help,
        },
    }
}

fn github_step(status: GitHubStatus, hivectl_ready: bool, browser: bool) -> Step {
    let help = |command| Help {
        todo: "sign in to GitHub",
        command,
        note: Some("No GitHub account?".to_owned()),
        link: Some(Link::GithubSignup),
    };
    match status {
        GitHubStatus::SignedIn => Step::ready(),
        _ if !hivectl_ready => Step::failing(HIVECTL_FIRST, help(None)),
        GitHubStatus::StoredSignInUnverified if browser => Step::failing(
            "Could not verify the saved GitHub sign-in. Sign in again in your browser.",
            help(None),
        ),
        GitHubStatus::StoredSignInUnverified => Step::failing(
            "Could not verify the saved GitHub sign-in. To use the GitHub CLI sign-in, run this command in a terminal. Then press Recheck setup.",
            help(Some("hivectl contribute github-sign-out")),
        ),
        GitHubStatus::SignedOut if browser => Step::failing("Sign in to GitHub in your browser.", help(None)),
        GitHubStatus::SignedOut => Step::failing(
            "Sign in with the GitHub CLI: in a terminal, run this command. Then press Recheck setup.",
            help(Some("gh auth login --web --scopes repo,read:org,workflow")),
        ),
    }
}

fn claude_step(place: Place, hivectl_ready: bool, browser: bool) -> Step {
    let sign_in = Help { todo: "sign in to Claude Code", ..Help::default() };
    if !hivectl_ready {
        return Step::failing(HIVECTL_FIRST, sign_in);
    }
    if browser {
        return Step::failing("Sign in to Claude Code in your browser.", sign_in);
    }
    match place {
        Place::OnPath => Step::failing(
            "In a terminal, run this command to sign in. Then press Recheck setup.",
            Help { command: Some("claude auth login"), ..sign_in },
        ),
        Place::LocalBin => Step::failing(&not_on_path("Claude Code"), LOG_OUT),
        Place::Nowhere => Step::failing(
            "Claude Code is not installed. In a terminal, run this command. Then press Recheck setup.",
            Help {
                todo: "install Claude Code, then sign in",
                command: Some("curl -fsSL https://claude.ai/install.sh | bash"),
                note: Some("The sign-in button comes here after that.".to_owned()),
                link: Some(Link::ClaudeInstall),
            },
        ),
    }
}

/// Where the host has a program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    /// Where Forager and hivectl look for it.
    OnPath,
    /// In `~/.local/bin`, which is not on the session's `PATH`: some systems
    /// add that folder at login, and only when it is there.
    LocalBin,
    Nowhere,
}

const LOG_OUT: Help = Help { todo: "log out and back in", command: None, note: None, link: None };

fn not_on_path(program: &str) -> String {
    format!("{program} is in ~/.local/bin, but your session does not look for programs there yet. Log out and back in, then open Forager again. If this step still fails, add ~/.local/bin to your PATH.")
}

const PLACE_SCRIPT: &str = r#"if command -v "$1" >/dev/null 2>&1; then echo path; elif [ -x "$HOME/.local/bin/$1" ]; then echo local; fi"#;

async fn place_of(program: &str) -> Place {
    place_in(&command_output("sh", &["-c", PLACE_SCRIPT, "sh", program]).await.map(|o| o.stdout).unwrap_or_default())
}

/// The answer of [`PLACE_SCRIPT`].
fn place_in(answer: &[u8]) -> Place {
    match answer.trim_ascii() {
        b"path" => Place::OnPath,
        b"local" => Place::LocalBin,
        _ => Place::Nowhere,
    }
}

fn missing(fix: &str) -> CheckResult {
    CheckResult::Missing {
        fix: fix.to_owned(),
    }
}

async fn command_output(program: &str, args: &[&str]) -> Option<std::process::Output> {
    timeout(
        Duration::from_secs(10),
        Command::from(crate::host::command(program))
            .args(args)
            .kill_on_drop(true)
            .output(),
    )
    .await
    .ok()?
    .ok()
    .filter(|output| output.status.success())
}

async fn check_container_runtime() -> Step {
    container_runtime_with(|program, args| async move {
        command_output(program, args).await.map(|output| output.stdout)
    })
    .await
}

/// [`check_container_runtime`] with the host given, for tests. `run` gives
/// what a command printed when it ran and exited 0, as [`command_output`]
/// does.
async fn container_runtime_with<F>(
    run: impl Fn(&'static str, &'static [&'static str]) -> F,
) -> Step
where
    F: Future<Output = Option<Vec<u8>>>,
{
    // `podman version` answers without setting up the rootless user
    // namespace, so it cannot tell whether a container could start.
    // `podman info` sets it up and reports the IDs it could map.
    let podman = run("podman", &["info", "--format", "json"]).await;
    let podman_maps_ids = podman.as_deref().and_then(podman_maps_subordinate_ids);
    if podman_maps_ids == Some(true) {
        return Step::ready();
    }
    // The daemon's own version: empty or an error when the daemon does not
    // answer, and a template that Podman's `docker` stand-in cannot fill.
    if run("docker", &["info", "--format", "{{.ServerVersion}}"])
        .await
        .is_some_and(|version| !version.trim_ascii().is_empty())
    {
        return Step::ready();
    }
    if podman_maps_ids == Some(false) {
        return Step::failing(
            PODMAN_WITHOUT_SUBORDINATE_IDS,
            Help {
                todo: "let Podman run containers for you",
                command: Some("podman system migrate"),
                note: None,
                link: Some(Link::PodmanIds),
            },
        );
    }
    if run("podman", &["version"]).await.is_some() {
        return Step::failing(
            PODMAN_INFO_FAILS,
            Help {
                todo: "fix the error of Podman",
                command: Some("podman info"),
                note: None,
                link: Some(Link::PodmanErrors),
            },
        );
    }
    let system = run("sh", &["-c", SYSTEM_SCRIPT]).await.unwrap_or_default();
    let help = Help {
        todo: "install a container runtime",
        link: Some(Link::PodmanInstall),
        ..Help::default()
    };
    match podman_install(&String::from_utf8_lossy(&system)) {
        PodmanInstall::Command { command, system } => Step::failing(
            "Install Podman: in a terminal, run this command. Then press Recheck setup.",
            Help {
                command: Some(command),
                note: Some(format!("This is the command for {system}.")),
                ..help
            },
        ),
        PodmanInstall::PartOfTheSystem => Step::failing(PODMAN_NOT_IN_IMAGE, help),
        PodmanInstall::Unknown => Step::failing(INSTALL_A_RUNTIME, help),
    }
}

const PODMAN_WITHOUT_SUBORDINATE_IDS: &str = "Podman cannot run containers for your user: it has no subordinate user and group IDs. Add them to /etc/subuid and /etc/subgid, then run this command in a terminal. Then press Recheck setup.";
const PODMAN_INFO_FAILS: &str = "Podman is installed but cannot run containers. In a terminal, run this command and fix the error it reports. Then press Recheck setup.";
const PODMAN_NOT_IN_IMAGE: &str = "Podman is normally part of a system like yours, but Forager cannot find it. Add it to your system, then press Recheck setup.";
const INSTALL_A_RUNTIME: &str = "Install Podman (recommended) or Docker. Then press Recheck setup.";

async fn check_hivectl(hivectl_path: Option<&str>) -> Step {
    let program = auth::hivectl_program(hivectl_path);
    if command_output(program, &["version"]).await.is_none() {
        let help = Help { todo: "install hivectl", link: Some(Link::HivectlInstall), ..Help::default() };
        return if hivectl_path.is_none() && place_of("hivectl").await == Place::LocalBin {
            Step::failing(&not_on_path("hivectl"), LOG_OUT)
        } else {
            Step::failing(INSTALL_HIVECTL, help)
        };
    }
    // Start refuses a hivectl that does not list `relay.start`
    // (`Relay::start`), so the checklist says it here, before sign-in and
    // joining. A `capabilities` reply that cannot be read counts as not
    // listing it: Start cannot read it either.
    let relay_control = command_output(program, &["capabilities", "-o", "json"])
        .await
        .and_then(|output| serde_json::from_slice::<serde_json::Value>(&output.stdout).ok())
        .is_some_and(|report| parse_capabilities(&report).hivectl_relay_control);
    if relay_control {
        Step::ready()
    } else {
        let reason = Reason::feature_missing("relay_control");
        Step::failing(
            &format!("{}. {}", reason.text(), reason.action().unwrap_or_default()),
            Help { todo: "update hivectl", link: Some(Link::HivectlInstall), ..Help::default() },
        )
    }
}

async fn check_claude_code_signin(hivectl_path: Option<&str>) -> bool {
    if let Some(status) = auth::claude_status_with(hivectl_path).await {
        return matches!(status.state, ClaudeState::SignedIn | ClaudeState::Expiring);
    }

    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct ClaudeAuthStatus {
        logged_in: bool,
    }
    // Older hivectl versions leave the login check to the host Claude CLI.
    command_output("claude", &["auth", "status", "--json"])
        .await
        .and_then(|output| serde_json::from_slice::<ClaudeAuthStatus>(&output.stdout).ok())
        .is_some_and(|status| status.logged_in)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::ready;

    /// `podman info --format json` (the part the check reads) from rootless
    /// Podman 6.2.1 with entries in /etc/subuid and /etc/subgid.
    const ROOTLESS_WITH_SUBORDINATE_IDS: &str = r#"{"host":{"idMappings":{
        "gidmap":[{"container_id":0,"host_id":1000,"size":1},{"container_id":1,"host_id":524288,"size":65536}],
        "uidmap":[{"container_id":0,"host_id":1000,"size":1},{"container_id":1,"host_id":524288,"size":65536}]},
        "security":{"rootless":true}}}"#;
    /// The same without those entries: Podman warns ("Using rootless single
    /// mapping into the namespace"), exits 0 and maps the user's own ID only.
    const ROOTLESS_SINGLE_MAPPING: &str = r#"{"host":{"idMappings":{
        "gidmap":[{"container_id":0,"host_id":1000,"size":1}],
        "uidmap":[{"container_id":0,"host_id":1000,"size":1}]},
        "security":{"rootless":true}}}"#;
    /// Podman run by root has no mappings to report.
    const ROOTFUL: &str =
        r#"{"host":{"idMappings":{"gidmap":null,"uidmap":null},"security":{"rootless":false}}}"#;

    /// What answers to `docker` on the fake host.
    #[derive(Clone, Copy)]
    enum Docker {
        NotInstalled,
        /// Docker with its daemon answering.
        Running,
        /// The docker client with no daemon to talk to.
        DaemonDown,
        /// The podman-docker package: `docker` runs Podman.
        PodmanStandIn,
    }

    /// A host for the runtime check. `run` answers as the host's programs
    /// do: what a command prints when it exits 0, `None` when it fails or
    /// the program is not installed.
    #[derive(Clone, Copy)]
    struct Host {
        podman_installed: bool,
        /// What `podman info --format json` prints; `None` when it fails.
        podman_info: Option<&'static str>,
        docker: Docker,
        /// What [`SYSTEM_SCRIPT`] prints; `None` when there is no `sh`.
        system: Option<&'static str>,
    }

    impl Host {
        fn podman(self, args: &[&str]) -> Option<&'static str> {
            if !self.podman_installed {
                return None;
            }
            match args {
                // Answers without setting up the rootless user namespace.
                ["version"] | ["--version"] => Some("podman version 6.2.1\n"),
                ["info", "--format", "json"] => self.podman_info,
                // Exit 125: an unknown command, or a template Podman cannot fill.
                _ => None,
            }
        }

        fn run(self, program: &str, args: &[&str]) -> Option<Vec<u8>> {
            let printed = match (program, self.docker) {
                ("podman", _) | ("docker", Docker::PodmanStandIn) => self.podman(args),
                ("sh", _) => self.system,
                ("docker", Docker::Running) => match args {
                    ["version"] | ["--version"] => Some("Docker version 29.1.3\n"),
                    ["info", "--format", "{{.ServerVersion}}"] => Some("29.1.3\n"),
                    _ => None,
                },
                ("docker", Docker::DaemonDown) => match args {
                    ["--version"] => Some("Docker version 29.1.3\n"),
                    // `docker info` with a format still exits 0 without a
                    // daemon: the error goes to stderr and the template
                    // prints an empty line. `docker version` exits 1.
                    ["info", "--format", _] => Some("\n"),
                    _ => None,
                },
                _ => None,
            };
            printed.map(|text| text.as_bytes().to_vec())
        }

        async fn step(self) -> Step {
            container_runtime_with(|program, args| ready(self.run(program, args))).await
        }

        async fn check(self) -> CheckResult {
            self.step().await.check
        }
    }

    fn podman_only(podman_info: Option<&'static str>) -> Host {
        Host { podman_installed: true, podman_info, docker: Docker::NotInstalled, system: None }
    }

    fn fix_of(result: CheckResult) -> String {
        match result {
            CheckResult::Missing { fix } => fix,
            CheckResult::Ok => panic!("the container runtime was reported ready"),
        }
    }

    #[tokio::test]
    async fn podman_without_subordinate_ids_is_not_ready() {
        let fix = fix_of(podman_only(Some(ROOTLESS_SINGLE_MAPPING)).check().await);
        assert!(fix.contains("/etc/subuid") && fix.contains("/etc/subgid"), "{fix}");
    }

    #[tokio::test]
    async fn podman_whose_info_fails_is_not_ready() {
        for podman_info in [None, Some("not an info report")] {
            let step = podman_only(podman_info).step().await;
            assert_eq!(step.help.unwrap().command, Some("podman info"));
            assert_eq!(fix_of(step.check), PODMAN_INFO_FAILS, "Podman is installed");
        }
    }

    #[tokio::test]
    async fn podmans_docker_stand_in_does_not_vouch_for_podman() {
        let host = Host { docker: Docker::PodmanStandIn, ..podman_only(Some(ROOTLESS_SINGLE_MAPPING)) };
        assert!(fix_of(host.check().await).contains("/etc/subuid"));
    }

    #[tokio::test]
    async fn podman_that_can_map_ids_is_ready() {
        for podman_info in [ROOTLESS_WITH_SUBORDINATE_IDS, ROOTFUL] {
            assert_eq!(podman_only(Some(podman_info)).check().await, CheckResult::Ok, "{podman_info}");
        }
    }

    #[tokio::test]
    async fn a_running_docker_is_ready_whatever_podman_says() {
        for (podman_installed, podman_info) in
            [(false, None), (true, None), (true, Some(ROOTLESS_SINGLE_MAPPING))]
        {
            let host = Host { podman_installed, podman_info, docker: Docker::Running, system: None };
            assert_eq!(host.check().await, CheckResult::Ok);
        }
    }

    #[tokio::test]
    async fn a_docker_without_its_daemon_is_not_ready() {
        for (podman_installed, podman_info) in
            [(false, None), (true, None), (true, Some(ROOTLESS_SINGLE_MAPPING))]
        {
            let host = Host { podman_installed, podman_info, docker: Docker::DaemonDown, system: None };
            assert_ne!(host.check().await, CheckResult::Ok);
        }
    }

    const NO_RUNTIME: Host =
        Host { podman_installed: false, podman_info: None, docker: Docker::NotInstalled, system: None };

    #[tokio::test]
    async fn no_runtime_gives_the_command_of_the_system() {
        let host = Host { system: Some("NAME=\"Fedora Linux\"\nID=fedora\n"), ..NO_RUNTIME };
        let step = host.step().await;
        assert_eq!(
            fix_of(step.check),
            "Install Podman: in a terminal, run this command. Then press Recheck setup."
        );
        let help = step.help.unwrap();
        assert_eq!(help.command, Some("sudo dnf install podman"));
        assert_eq!(help.note.as_deref(), Some("This is the command for Fedora Linux."));
        assert_eq!(help.link, Some(Link::PodmanInstall));
    }

    #[tokio::test]
    async fn no_runtime_without_a_known_command_gives_the_link_only() {
        let image = "ID=fedora\n\nFORAGER_IMAGE_BASED=1\n";
        for (system, fix) in [
            (None, INSTALL_A_RUNTIME),
            (Some("ID=nixos\n"), INSTALL_A_RUNTIME),
            (Some(image), PODMAN_NOT_IN_IMAGE),
        ] {
            let step = Host { system, ..NO_RUNTIME }.step().await;
            assert_eq!(fix_of(step.check), fix);
            let help = step.help.unwrap();
            assert_eq!((help.command, help.link), (None, Some(Link::PodmanInstall)));
        }
    }

    #[test]
    fn the_sign_ins_name_no_terminal_command_before_hivectl_is_ready() {
        let steps = [
            github_step(GitHubStatus::SignedOut, false, false),
            github_step(GitHubStatus::StoredSignInUnverified, false, false),
            claude_step(Place::Nowhere, false, false),
        ];
        for step in steps {
            assert_eq!(step.help.unwrap().command, None);
            assert_eq!(fix_of(step.check), HIVECTL_FIRST);
        }
        assert_eq!(github_step(GitHubStatus::SignedIn, false, false), Step::ready());
    }

    #[test]
    fn a_command_is_the_way_only_when_hivectl_has_no_browser_sign_in() {
        let command = |step: Step| step.help.unwrap().command;
        assert_eq!(command(github_step(GitHubStatus::SignedOut, true, true)), None);
        assert_eq!(command(github_step(GitHubStatus::StoredSignInUnverified, true, true)), None);
        assert_eq!(
            command(github_step(GitHubStatus::SignedOut, true, false)),
            Some("gh auth login --web --scopes repo,read:org,workflow")
        );
        assert_eq!(
            command(github_step(GitHubStatus::StoredSignInUnverified, true, false)),
            Some("hivectl contribute github-sign-out")
        );
        assert_eq!(command(claude_step(Place::OnPath, true, true)), None);
        assert_eq!(command(claude_step(Place::OnPath, true, false)), Some("claude auth login"));
    }

    #[test]
    fn a_claude_code_that_is_not_installed_is_not_only_signed_out() {
        let step = claude_step(Place::Nowhere, true, false);
        let help = step.help.unwrap();
        assert_eq!(help.command, Some("curl -fsSL https://claude.ai/install.sh | bash"));
        assert_eq!(help.link, Some(Link::ClaudeInstall));
        assert!(fix_of(step.check).starts_with("Claude Code is not installed."));

        let step = claude_step(Place::LocalBin, true, false);
        assert_eq!(step.help.unwrap().command, None);
        assert!(fix_of(step.check).contains("Log out and back in"));
    }

    #[test]
    fn a_program_is_found_on_the_path_or_in_local_bin() {
        let place = |home: &str, path: &str, program: &str| {
            let output = std::process::Command::new("/bin/sh")
                .args(["-c", PLACE_SCRIPT, "sh", program])
                .env("HOME", home)
                .env("PATH", path)
                .output()
                .unwrap();
            assert!(output.status.success());
            place_in(&output.stdout)
        };
        let home = std::env::temp_dir().join(format!("forager-place-{}", std::process::id()));
        let bin = home.join(".local/bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::os::unix::fs::symlink("/bin/sh", bin.join("claude")).unwrap();
        let (home_dir, bin_dir) = (home.to_str().unwrap(), bin.to_str().unwrap());
        assert_eq!(place(home_dir, "/nowhere", "claude"), Place::LocalBin);
        assert_eq!(place(home_dir, bin_dir, "claude"), Place::OnPath);
        assert_eq!(place(home_dir, bin_dir, "hivectl"), Place::Nowhere);
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn client_id_defaults_to_hives_own_login() {
        assert_eq!(client_id_from(None, None), DEFAULT_GITHUB_CLIENT_ID);
        assert_eq!(client_id_from(Some("  ".into()), Some("")), DEFAULT_GITHUB_CLIENT_ID);
        assert_eq!(client_id_from(None, Some("build-id")), "build-id");
        assert_eq!(client_id_from(Some("launch-id".into()), Some("build-id")), "launch-id");
    }

    /// A stand-in hivectl from `tests/fixtures`. The scripts are checked in
    /// as executables, so no test writes a file and then runs it.
    fn fake_hivectl(name: &str) -> String {
        format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))
    }

    const UPDATE_HIVECTL: &str = "This hivectl cannot start or control relays yet. Update hivectl to a release with relay control (hivecommons/hive#24535)";

    #[tokio::test]
    async fn a_hivectl_without_relay_start_fails_the_hivectl_check() {
        let hivectl = fake_hivectl("hivectl-without-relay-start");
        assert_eq!(check_hivectl(Some(&hivectl)).await.check, missing(UPDATE_HIVECTL));
    }

    #[tokio::test]
    async fn a_hivectl_without_a_capabilities_command_fails_the_hivectl_check() {
        let hivectl = fake_hivectl("hivectl-without-capabilities");
        assert_eq!(check_hivectl(Some(&hivectl)).await.check, missing(UPDATE_HIVECTL));
    }

    #[tokio::test]
    async fn a_hivectl_with_relay_start_passes_the_hivectl_check() {
        let hivectl = fake_hivectl("hivectl-with-relay-start");
        assert_eq!(check_hivectl(Some(&hivectl)).await.check, CheckResult::Ok);
    }

    #[tokio::test]
    async fn a_hivectl_that_is_not_installed_is_still_told_to_install() {
        let hivectl = fake_hivectl("no-such-hivectl");
        assert_eq!(check_hivectl(Some(&hivectl)).await.check, missing(INSTALL_HIVECTL));
    }

    /// A failing step comes with what helps, as the frontends show it.
    #[tokio::test]
    async fn a_failing_step_comes_with_what_helps() {
        let hivectl = fake_hivectl("hivectl-without-relay-start");
        let view = serde_json::to_value(run_setup_checks_with(Some(&hivectl)).await).unwrap();
        assert_eq!(view["help"]["hivectl"]["todo"], "update hivectl");
        assert_eq!(view["help"]["hivectl"]["link"], "hivectl_install");
    }
}
