//! First-run setup checks: container runtime, hivectl, GitHub sign-in, Claude Code sign-in.

use crate::core::{
    state::{CheckResult, SetupChecks},
    reason::Reason,
};
use tokio::process::Command as TokioCommand;

/// Run all setup checks and return results.
pub async fn run_setup_checks() -> SetupChecks {
    let mut checks = SetupChecks {
        container_runtime: CheckResult::Ok,
        hivectl: CheckResult::Ok,
        github_signin: CheckResult::Ok,
        claude_signin: CheckResult::Ok,
        consent: CheckResult::Ok,
    };

    checks.container_runtime = check_container_runtime().await;
    checks.hivectl = check_hivectl().await;
    checks.github_signin = check_github_signin().await;
    checks.claude_signin = check_claude_code_signin().await;
    // Consent is checked separately when joining a hive

    checks
}

/// Check for a container runtime (Podman or Docker).
async fn check_container_runtime() -> CheckResult {
    if TokioCommand::new("podman")
        .arg("version")
        .output()
        .await
        .map(|o| o.status.success())
        .unwrap_or(false)
    {
        return CheckResult::Ok;
    }

    if TokioCommand::new("docker")
        .arg("version")
        .output()
        .await
        .map(|o| o.status.success())
        .unwrap_or(false)
    {
        return CheckResult::Ok;
    }

    CheckResult::Missing {
        fix: "Install Podman (recommended) or Docker, then restart Forager".to_string(),
    }
}

/// Check for hivectl in PATH.
async fn check_hivectl() -> CheckResult {
    if TokioCommand::new("hivectl")
        .arg("version")
        .output()
        .await
        .map(|o| o.status.success())
        .unwrap_or(false)
    {
        return CheckResult::Ok;
    }

    CheckResult::Missing {
        fix: "Install hivectl from https://github.com/hivecommons/hive/releases, then restart Forager".to_string(),
    }
}

/// Check GitHub sign-in status via hivectl or gh CLI.
async fn check_github_signin() -> CheckResult {
    if let Ok(output) = TokioCommand::new("hivectl")
        .args(["auth", "status", "-o", "json"])
        .output()
        .await
    {
        if output.status.success() {
            if let Ok(json) = serde_json::from_slice::<serde_json::Value>(&output.stdout) {
                if json.get("github_signed_in").and_then(|v| v.as_bool()).unwrap_or(false) {
                    return CheckResult::Ok;
                }
            }
        }
    }

    if TokioCommand::new("gh")
        .args(["auth", "status"])
        .output()
        .await
        .map(|o| o.status.success())
        .unwrap_or(false)
    {
        return CheckResult::Ok;
    }

    CheckResult::Missing {
        fix: "Click 'Sign in to GitHub' to authenticate in your browser".to_string(),
    }
}

/// Check Claude Code sign-in status.
async fn check_claude_code_signin() -> CheckResult {
    if let Ok(output) = TokioCommand::new("claude")
        .args(["auth", "status"])
        .output()
        .await
    {
        if output.status.success() {
            let stdout = String::from_utf8_lossy(&output.stdout);
            if stdout.contains("Signed in") || stdout.contains("authenticated") {
                return CheckResult::Ok;
            }
        }
    }

    let creds_path = dirs::home_dir()
        .map(|h| h.join(".claude").join(".credentials.json"));
    if let Some(path) = creds_path {
        if path.exists() {
            return CheckResult::Ok;
        }
    }

    CheckResult::Missing {
        fix: "Run 'claude auth login' or click 'Sign in to Claude Code'".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::state::CheckResult;

    #[test]
    fn check_result_ok() {
        let r = CheckResult::Ok;
        assert_eq!(r, CheckResult::Ok);
    }

    #[test]
    fn check_result_missing() {
        let r = CheckResult::Missing { fix: "install it".to_string() };
        assert_ne!(r, CheckResult::Ok);
    }
}
