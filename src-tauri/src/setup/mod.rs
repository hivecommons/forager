//! First-run prerequisite and sign-in checks.

use crate::core::state::{CheckResult, SetupPrerequisites};
use forager_core::hive::hivectl::auth::{self, AuthCapabilities, ClaudeState, GitHubStatus};
use forager_core::hive::hivectl::parse_capabilities;
use forager_core::Reason;
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::time::Duration;
use tokio::{process::Command, time::timeout};

pub const GITHUB_FALLBACK: &str =
    "Sign in with the GitHub CLI: gh auth login --web --scopes repo,read:org,workflow";
pub const CLAUDE_FALLBACK: &str =
    "Install Claude Code if needed, then run claude auth login and recheck.";

#[derive(Serialize)]
pub struct SetupView {
    #[serde(flatten)]
    pub checks: SetupPrerequisites,
    github_browser_signin: bool,
    claude_browser_signin: bool,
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
    let (caps, runtime, hivectl, github, claude) = tokio::join!(
        AuthCapabilities::detect_with(hivectl_path),
        check_container_runtime(),
        check_hivectl(hivectl_path),
        auth::github_status(),
        check_claude_code_signin(hivectl_path),
    );
    let github_browser_signin = caps.supports("github.sign_in_stdin");
    let claude_browser_signin = caps.supports("ai_login.claude");

    SetupView {
        checks: SetupPrerequisites {
            container_runtime: runtime,
            hivectl,
            github_signin: match github {
                GitHubStatus::SignedIn => CheckResult::Ok,
                GitHubStatus::StoredSignInUnverified if github_browser_signin => missing(
                    "Could not verify the saved GitHub sign-in. Sign in again in your browser.",
                ),
                GitHubStatus::StoredSignInUnverified => missing(
                    "Could not verify the saved GitHub sign-in. Run hivectl contribute github-sign-out to use the GitHub CLI sign-in.",
                ),
                GitHubStatus::SignedOut if github_browser_signin => {
                    missing("Sign in to GitHub in your browser.")
                }
                GitHubStatus::SignedOut => missing(GITHUB_FALLBACK),
            },
            claude_signin: if claude {
                CheckResult::Ok
            } else if claude_browser_signin {
                missing("Sign in to Claude Code in your browser.")
            } else {
                missing(CLAUDE_FALLBACK)
            },
        },
        github_browser_signin,
        claude_browser_signin,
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

async fn check_container_runtime() -> CheckResult {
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
) -> CheckResult
where
    F: Future<Output = Option<Vec<u8>>>,
{
    // `podman version` answers without setting up the rootless user
    // namespace, so it cannot tell whether a container could start.
    // `podman info` sets it up and reports the IDs it could map.
    let podman = run("podman", &["info", "--format", "json"]).await;
    let podman_maps_ids = podman.as_deref().and_then(podman_maps_subordinate_ids);
    if podman_maps_ids == Some(true) {
        return CheckResult::Ok;
    }
    // The daemon's own version: empty or an error when the daemon does not
    // answer, and a template that Podman's `docker` stand-in cannot fill.
    if run("docker", &["info", "--format", "{{.ServerVersion}}"])
        .await
        .is_some_and(|version| !version.trim_ascii().is_empty())
    {
        return CheckResult::Ok;
    }
    if podman_maps_ids == Some(false) {
        missing(PODMAN_WITHOUT_SUBORDINATE_IDS)
    } else if run("podman", &["version"]).await.is_some() {
        missing(PODMAN_INFO_FAILS)
    } else {
        missing("Install Podman (recommended) or Docker, then restart Forager.")
    }
}

const PODMAN_WITHOUT_SUBORDINATE_IDS: &str = "Podman cannot run containers for your user: it has no subordinate user and group IDs. Add them to /etc/subuid and /etc/subgid (see https://github.com/containers/podman/blob/main/docs/tutorials/rootless_tutorial.md), run podman system migrate, then recheck.";
const PODMAN_INFO_FAILS: &str = "Podman is installed but cannot run containers. Run podman info in a terminal, fix the error it reports, then recheck.";

/// Whether the Podman behind this `podman info --format json` report can
/// map the IDs an image needs: `None` when it is not such a report.
///
/// Rootless Podman without entries in /etc/subuid and /etc/subgid still
/// runs, and `podman info` still exits 0, but only the user's own ID is
/// mapped into its namespace (`host.idMappings` has one ID). An image with
/// files of a second user, as hive's relay image has, then cannot be
/// unpacked. Podman run by root reports no mappings and needs none.
fn podman_maps_subordinate_ids(info: &[u8]) -> Option<bool> {
    #[derive(Deserialize)]
    struct Info {
        host: Host,
    }
    #[derive(Deserialize)]
    struct Host {
        #[serde(rename = "idMappings")]
        id_mappings: Option<IdMappings>,
    }
    #[derive(Deserialize)]
    struct IdMappings {
        uidmap: Option<Vec<IdMap>>,
        gidmap: Option<Vec<IdMap>>,
    }
    #[derive(Deserialize)]
    struct IdMap {
        size: u64,
    }
    fn more_than_one_id(map: Option<Vec<IdMap>>) -> bool {
        // No mappings at all is Podman run by root.
        map.filter(|map| !map.is_empty())
            .is_none_or(|map| map.iter().map(|range| range.size).sum::<u64>() > 1)
    }

    let info: Info = serde_json::from_slice(info).ok()?;
    Some(info.host.id_mappings.is_none_or(|mappings| {
        more_than_one_id(mappings.uidmap) && more_than_one_id(mappings.gidmap)
    }))
}

async fn check_hivectl(hivectl_path: Option<&str>) -> CheckResult {
    let program = auth::hivectl_program(hivectl_path);
    if command_output(program, &["version"]).await.is_none() {
        return missing("Install hivectl from https://github.com/hivecommons/hive/releases, then restart Forager.");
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
        CheckResult::Ok
    } else {
        let reason = Reason::feature_missing("relay_control");
        missing(&format!("{}. {}", reason.text(), reason.action().unwrap_or_default()))
    }
}

async fn check_claude_code_signin(hivectl_path: Option<&str>) -> bool {
    if let Some(status) = auth::claude_status_with(hivectl_path).await {
        return matches!(status.state, ClaudeState::SignedIn | ClaudeState::Expiring);
    }

    #[derive(Deserialize)]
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

    const INSTALL_A_RUNTIME: &str = "Install Podman (recommended) or Docker, then restart Forager.";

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

        async fn check(self) -> CheckResult {
            container_runtime_with(|program, args| ready(self.run(program, args))).await
        }
    }

    fn podman_only(podman_info: Option<&'static str>) -> Host {
        Host { podman_installed: true, podman_info, docker: Docker::NotInstalled }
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
            let fix = fix_of(podman_only(podman_info).check().await);
            assert!(fix.contains("podman info"), "{fix}");
            assert_ne!(fix, INSTALL_A_RUNTIME, "Podman is installed");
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
            let host = Host { podman_installed, podman_info, docker: Docker::Running };
            assert_eq!(host.check().await, CheckResult::Ok);
        }
    }

    #[tokio::test]
    async fn a_docker_without_its_daemon_is_not_ready() {
        for (podman_installed, podman_info) in
            [(false, None), (true, None), (true, Some(ROOTLESS_SINGLE_MAPPING))]
        {
            let host = Host { podman_installed, podman_info, docker: Docker::DaemonDown };
            assert_ne!(host.check().await, CheckResult::Ok);
        }
    }

    #[tokio::test]
    async fn no_runtime_keeps_the_install_fix() {
        let host = Host { podman_installed: false, podman_info: None, docker: Docker::NotInstalled };
        assert_eq!(fix_of(host.check().await), INSTALL_A_RUNTIME);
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

    const INSTALL_HIVECTL: &str =
        "Install hivectl from https://github.com/hivecommons/hive/releases, then restart Forager.";
    const UPDATE_HIVECTL: &str = "This hivectl cannot start or control relays yet. Update hivectl to a release with relay control (hivecommons/hive#24535)";

    #[tokio::test]
    async fn a_hivectl_without_relay_start_fails_the_hivectl_check() {
        let hivectl = fake_hivectl("hivectl-without-relay-start");
        assert_eq!(check_hivectl(Some(&hivectl)).await, missing(UPDATE_HIVECTL));
    }

    #[tokio::test]
    async fn a_hivectl_without_a_capabilities_command_fails_the_hivectl_check() {
        let hivectl = fake_hivectl("hivectl-without-capabilities");
        assert_eq!(check_hivectl(Some(&hivectl)).await, missing(UPDATE_HIVECTL));
    }

    #[tokio::test]
    async fn a_hivectl_with_relay_start_passes_the_hivectl_check() {
        let hivectl = fake_hivectl("hivectl-with-relay-start");
        assert_eq!(check_hivectl(Some(&hivectl)).await, CheckResult::Ok);
    }

    #[tokio::test]
    async fn a_hivectl_that_is_not_installed_is_still_told_to_install() {
        let hivectl = fake_hivectl("no-such-hivectl");
        assert_eq!(check_hivectl(Some(&hivectl)).await, missing(INSTALL_HIVECTL));
    }
}
