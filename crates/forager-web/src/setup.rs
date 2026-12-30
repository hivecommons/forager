//! First-run prerequisite and sign-in checks, ported from the window's
//! `src-tauri/src/setup` unchanged in its behaviour: the same checks, the
//! same sentences and the same help, so the first-run page reads the same
//! in a browser tab as it did in the window.

use forager_core::hive::hivectl::auth::{self, AuthCapabilities, ClaudeState, GitHubStatus};
use forager_core::hive::hivectl::{download, parse_capabilities};
use forager_core::host::podman_maps_subordinate_ids;
use forager_core::state::{CheckResult, SetupPrerequisites};
use forager_core::Reason;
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
        Command::from(forager_core::host::command(program))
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

// What the Welcome page shows with a step that is still to do: the command to
// run, and where to read more. Ported from the window's
// `src-tauri/src/setup/help.rs`.

/// What helps with a setup check that fails. The check's own `fix` is the
/// sentence above it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Help {
    /// The step in a few words, for the line beside Continue.
    pub todo: &'static str,
    /// The command to run in a terminal, which the page offers to copy.
    pub command: Option<&'static str>,
    /// A sentence below the command.
    pub note: Option<String>,
    /// The page to read more on.
    pub link: Option<Link>,
}

/// The pages the Welcome page links to. Only the name goes to the page: it
/// has the addresses itself (`LINKS` in `ui/setup-steps.ts`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Link {
    PodmanInstall,
    PodmanIds,
    PodmanErrors,
    HivectlYourself,
    HivectlInstall,
    ClaudeInstall,
    GithubSignup,
}

/// Prints the host's os-release and, for a system that comes as an image,
/// one line more. Such a system's package manager cannot install into it.
pub const SYSTEM_SCRIPT: &str = "cat /etc/os-release 2>/dev/null || cat /usr/lib/os-release 2>/dev/null; if [ -e /run/ostree-booted ]; then echo; echo FORAGER_IMAGE_BASED=1; fi; true";

/// How Podman gets onto the host.
#[derive(Debug, PartialEq, Eq)]
pub enum PodmanInstall {
    /// With this command, on the system of this name.
    Command { command: &'static str, system: String },
    /// It is part of the system's image.
    PartOfTheSystem,
    /// Forager has no command for this system.
    Unknown,
}

/// Systems that are like one below, but cannot be changed by its package
/// manager.
const READ_ONLY_SYSTEMS: [&str; 5] =
    ["steamos", "opensuse-microos", "opensuse-aeon", "opensuse-kalpa", "opensuse-leap-micro"];

/// How to install Podman on the host that printed `system` for
/// [`SYSTEM_SCRIPT`].
pub fn podman_install(system: &str) -> PodmanInstall {
    let value = |key: &str| {
        system
            .lines()
            .find_map(|line| line.trim().strip_prefix(key)?.strip_prefix('='))
            .map(|value| value.trim_matches(['"', '\'']))
            .filter(|value| !value.is_empty())
    };
    if value("FORAGER_IMAGE_BASED").is_some() {
        return PodmanInstall::PartOfTheSystem;
    }
    let id = value("ID").unwrap_or_default();
    if READ_ONLY_SYSTEMS.contains(&id) {
        return PodmanInstall::Unknown;
    }
    // The system itself first, then what it says it is like, closest first.
    let command = std::iter::once(id)
        .chain(value("ID_LIKE").unwrap_or_default().split_whitespace())
        .find_map(|id| match id {
            "fedora" => Some("sudo dnf install podman"),
            "debian" | "ubuntu" => Some("sudo apt install podman"),
            "arch" => Some("sudo pacman -S podman"),
            "opensuse" | "suse" | "opensuse-leap" | "opensuse-tumbleweed" => {
                Some("sudo zypper install podman")
            }
            _ => None,
        });
    match command {
        Some(command) => PodmanInstall::Command {
            command,
            system: value("NAME").unwrap_or("your system").to_owned(),
        },
        None => PodmanInstall::Unknown,
    }
}

#[cfg(test)]
#[path = "setup_tests.rs"]
mod tests;
