//! First-run prerequisite and sign-in checks.

use crate::core::state::{CheckResult, SetupChecks};
use forager_core::hive::hivectl::auth::{self, AuthCapabilities, ClaudeState};
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tokio::{process::Command, time::timeout};

pub const GITHUB_FALLBACK: &str =
    "Sign in with the GitHub CLI: gh auth login --web --scopes repo,read:org,workflow";
pub const CLAUDE_FALLBACK: &str =
    "Install Claude Code if needed, then run claude auth login and recheck.";

#[derive(Serialize)]
pub struct SetupView {
    #[serde(flatten)]
    checks: SetupChecks,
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

pub async fn run_setup_checks(github_saved: bool) -> SetupView {
    run_setup_checks_with(None, github_saved).await
}

pub async fn run_setup_checks_with(hivectl_path: Option<&str>, github_saved: bool) -> SetupView {
    let (caps, runtime, hivectl, github, claude) = tokio::join!(
        AuthCapabilities::detect_with(hivectl_path),
        check_container_runtime(),
        check_hivectl(hivectl_path),
        github_signed_in(github_saved),
        check_claude_code_signin(hivectl_path),
    );
    let github_browser_signin = caps.supports("github.sign_in_stdin");
    let claude_browser_signin = caps.supports("ai_login.claude");

    SetupView {
        checks: SetupChecks {
            container_runtime: runtime,
            hivectl,
            github_signin: if github {
                CheckResult::Ok
            } else if github_browser_signin {
                missing("Sign in to GitHub in your browser.")
            } else {
                missing(GITHUB_FALLBACK)
            },
            claude_signin: if claude {
                CheckResult::Ok
            } else if claude_browser_signin {
                missing("Sign in to Claude Code in your browser.")
            } else {
                missing(CLAUDE_FALLBACK)
            },
            consent: CheckResult::Ok,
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
        Command::new(program).args(args).kill_on_drop(true).output(),
    )
    .await
    .ok()?
    .ok()
    .filter(|output| output.status.success())
}

async fn check_container_runtime() -> CheckResult {
    if command_output("podman", &["version"]).await.is_some()
        || command_output("docker", &["version"]).await.is_some()
    {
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

pub async fn github_signed_in(github_saved: bool) -> bool {
    if command_output("gh", &["api", "user", "--hostname", "github.com"])
        .await
        .is_some()
    {
        return true;
    }
    // A sign-in handed to hivectl in an earlier session is still hivectl's to
    // use after Forager restarts. The session flag covers a config directory
    // the app cannot see.
    auth::github_sign_in_stored() || github_saved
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

    #[test]
    fn client_id_defaults_to_hives_own_login() {
        assert_eq!(client_id_from(None, None), DEFAULT_GITHUB_CLIENT_ID);
        assert_eq!(client_id_from(Some("  ".into()), Some("")), DEFAULT_GITHUB_CLIENT_ID);
        assert_eq!(client_id_from(None, Some("build-id")), "build-id");
        assert_eq!(client_id_from(Some("launch-id".into()), Some("build-id")), "launch-id");
    }
}
