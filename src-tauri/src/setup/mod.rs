//! First-run prerequisite and sign-in checks.

use crate::core::state::{CheckResult, SetupPrerequisites};
use forager_core::hive::hivectl::auth::{self, AuthCapabilities, ClaudeState, GitHubStatus};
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
    if run("podman", &["version"]).await.is_some() || run("docker", &["version"]).await.is_some() {
        CheckResult::Ok
    } else {
        missing("Install Podman (recommended) or Docker, then restart Forager.")
    }
}

async fn check_hivectl(hivectl_path: Option<&str>) -> CheckResult {
    if command_output(auth::hivectl_program(hivectl_path), &["version"]).await.is_some() {
        CheckResult::Ok
    } else {
        missing("Install hivectl from https://github.com/hivecommons/hive/releases, then restart Forager.")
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
}
