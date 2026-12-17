//! Contributor sign-in commands. Child output is never included in errors,
//! except the fixed `error` summary hivectl's `ai-login` stream ends with.

use crate::hive::HiveError;
use reqwest::Url;
use serde::Deserialize;
use std::ffi::OsString;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::io::Write;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::time::timeout;

const CLAUDE_SCHEMA: &str = "hive.ai_login/v1";
const CLAUDE_ERROR: &str = "Claude Code sign-in failed. Try signing in again.";

#[derive(Default, Deserialize)]
pub struct AuthCapabilities {
    #[serde(default)]
    features: Vec<Feature>,
    #[serde(default)]
    feature_availability: Vec<FeatureAvailability>,
}

/// One entry of the top-level `feature_availability` report: whether a
/// feature hivectl supports can run on this host.
#[derive(Deserialize)]
pub struct FeatureAvailability {
    pub name: String,
    pub available: bool,
}

/// Whether `feature_availability` marks `feature` unusable on this host.
/// A feature it does not list is taken as usable.
pub fn reported_unavailable(availability: &[FeatureAvailability], feature: &str) -> bool {
    availability
        .iter()
        .any(|entry| entry.name == feature && !entry.available)
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Feature {
    Name(String),
    Availability { name: String, available: bool },
}

/// The program to spawn for hivectl: the configured path, or `hivectl` on
/// `PATH` when none is set.
pub fn hivectl_program(path: Option<&str>) -> &str {
    path.unwrap_or("hivectl")
}

impl AuthCapabilities {
    pub async fn detect() -> Self {
        Self::detect_with(None).await
    }

    pub async fn detect_with(hivectl_path: Option<&str>) -> Self {
        read_json(hivectl_path, &["capabilities", "-o", "json"])
            .await
            .unwrap_or_default()
    }

    pub fn supports(&self, feature: &str) -> bool {
        if reported_unavailable(&self.feature_availability, feature) {
            return false;
        }
        self.features.iter().any(|entry| match entry {
            Feature::Name(name) => name == feature,
            Feature::Availability { name, available } => name == feature && *available,
        })
    }
}

async fn read_json<T: serde::de::DeserializeOwned>(
    hivectl_path: Option<&str>,
    args: &[&str],
) -> Option<T> {
    let output = timeout(
        Duration::from_secs(5),
        Command::new(hivectl_program(hivectl_path))
            .args(args)
            .kill_on_drop(true)
            .output(),
    )
    .await
    .ok()?
    .ok()?;
    if output.status.success() {
        serde_json::from_slice(&output.stdout).ok()
    } else {
        None
    }
}

/// Whether hivectl holds a GitHub sign-in made through `contribute
/// github-sign-in`. hivectl has no status query for it, so this checks for the
/// file it keeps in its contributor config directory (`gh/hosts.yml` under
/// `HIVE_CONTRIBUTOR_CONFIG_DIR`, or `~/.config/hive`). Only the file's
/// presence is checked; Forager never reads the token.
pub fn github_sign_in_stored() -> bool {
    let override_dir = std::env::var_os("HIVE_CONTRIBUTOR_CONFIG_DIR");
    contributor_config_dir(override_dir, dirs::home_dir())
        .is_some_and(|dir| github_sign_in_stored_in(&dir))
}

fn contributor_config_dir(
    override_dir: Option<OsString>,
    home: Option<PathBuf>,
) -> Option<PathBuf> {
    override_dir
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .or_else(|| home.map(|home| home.join(".config").join("hive")))
}

fn github_sign_in_stored_in(config_dir: &Path) -> bool {
    config_dir.join("gh").join("hosts.yml").is_file()
}

#[derive(Deserialize)]
pub struct ClaudeStatus {
    pub state: ClaudeState,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClaudeState {
    SignedIn,
    Expiring,
    Expired,
    SignedOut,
}

pub async fn claude_status() -> Option<ClaudeStatus> {
    claude_status_with(None).await
}

pub async fn claude_status_with(hivectl_path: Option<&str>) -> Option<ClaudeStatus> {
    read_json(hivectl_path, &["ai-login", "claude", "--status", "-o", "json"]).await
}

pub(super) fn store_github_sign_in(
    mut command: std::process::Command,
    token: &str,
) -> Result<(), HiveError> {
    #[derive(Deserialize)]
    struct Outcome {
        ok: bool,
    }

    let failed = || HiveError::Other("hivectl could not save the GitHub sign-in.".into());
    let mut child = command
        .args(["contribute", "github-sign-in", "--stdin", "-o", "json"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| failed())?;
    let written = child.stdin.take().unwrap().write_all(token.as_bytes());
    let output = child.wait_with_output().map_err(|_| failed())?;
    let accepted = serde_json::from_slice::<Outcome>(&output.stdout).is_ok_and(|result| result.ok);
    if written.is_ok() && output.status.success() && accepted {
        Ok(())
    } else {
        Err(failed())
    }
}

#[derive(Deserialize)]
struct ClaudeEvent {
    schema: Option<String>,
    #[serde(flatten)]
    kind: ClaudeEventKind,
}

#[derive(Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
enum ClaudeEventKind {
    OpenUrl {
        url: String,
    },
    NeedCode,
    Done {
        ok: bool,
        #[serde(default)]
        error: Option<String>,
    },
}

/// The message for a stream that ended with `{"event":"done","ok":false}`:
/// hivectl's fixed failure summary when it gave one, else the generic retry.
fn claude_failure(error: Option<String>) -> String {
    let reason: String = error
        .as_deref()
        .unwrap_or_default()
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(500)
        .collect();
    let reason = reason.trim();
    if reason.is_empty() {
        CLAUDE_ERROR.into()
    } else {
        format!("Claude Code sign-in failed: {reason}")
    }
}

pub async fn sign_in_claude<F>(
    open_browser: impl FnOnce(&str) -> Result<(), &'static str>,
    request_code: impl FnOnce() -> F,
) -> Result<(), String>
where
    F: Future<Output = Option<String>>,
{
    sign_in_claude_with(None, open_browser, request_code).await
}

pub async fn sign_in_claude_with<F>(
    hivectl_path: Option<&str>,
    open_browser: impl FnOnce(&str) -> Result<(), &'static str>,
    request_code: impl FnOnce() -> F,
) -> Result<(), String>
where
    F: Future<Output = Option<String>>,
{
    let mut command = Command::new(hivectl_program(hivectl_path));
    command.args(["ai-login", "claude", "-o", "json"]);
    timeout(
        Duration::from_secs(600),
        drive_claude_login(command, open_browser, request_code),
    )
    .await
    .map_err(|_| "Claude Code sign-in timed out. Start sign-in again.")?
}

async fn drive_claude_login<F>(
    mut command: Command,
    open_browser: impl FnOnce(&str) -> Result<(), &'static str>,
    request_code: impl FnOnce() -> F,
) -> Result<(), String>
where
    F: Future<Output = Option<String>>,
{
    let mut child = command
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| CLAUDE_ERROR)?;
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut open_browser = Some(open_browser);
    let mut request_code = Some(request_code);
    let mut first = true;
    while let Some(line) = lines.next_line().await.map_err(|_| CLAUDE_ERROR)? {
        let event = serde_json::from_str::<ClaudeEvent>(&line).map_err(|_| CLAUDE_ERROR)?;
        if (first || event.schema.is_some()) && event.schema.as_deref() != Some(CLAUDE_SCHEMA) {
            return Err(CLAUDE_ERROR.into());
        }
        first = false;
        match event.kind {
            ClaudeEventKind::OpenUrl { url } => {
                let url = Url::parse(&url).map_err(|_| CLAUDE_ERROR)?;
                if url.scheme() != "https"
                    || url.host_str() != Some("claude.ai")
                    || url.port().is_some()
                    || !url.username().is_empty()
                    || url.password().is_some()
                    || url.path() != "/oauth/authorize"
                {
                    return Err(CLAUDE_ERROR.into());
                }
                open_browser.take().ok_or(CLAUDE_ERROR)?(url.as_str())?;
            }
            ClaudeEventKind::NeedCode if open_browser.is_none() => {
                let code = request_code.take().ok_or(CLAUDE_ERROR)?()
                    .await
                    .ok_or("Claude Code sign-in was canceled.")?;
                let code = code.trim();
                if code.is_empty() || code.len() > 4096 || code.chars().any(char::is_whitespace) {
                    return Err("Enter the sign-in code from Claude Code.".into());
                }
                let mut stdin = child.stdin.take().ok_or(CLAUDE_ERROR)?;
                stdin
                    .write_all(code.as_bytes())
                    .await
                    .map_err(|_| CLAUDE_ERROR)?;
                stdin.write_all(b"\n").await.map_err(|_| CLAUDE_ERROR)?;
            }
            ClaudeEventKind::Done { ok: true, .. } if open_browser.is_none() => {
                drop(child.stdin.take());
                // Drain the pipe before waiting so even extra output cannot stall exit.
                tokio::io::copy(&mut lines.into_inner(), &mut tokio::io::sink())
                    .await
                    .map_err(|_| CLAUDE_ERROR)?;
                if child.wait().await.map_err(|_| CLAUDE_ERROR)?.success() {
                    return Ok(());
                }
                return Err(CLAUDE_ERROR.into());
            }
            ClaudeEventKind::Done { ok: false, error } => return Err(claude_failure(error)),
            _ => return Err(CLAUDE_ERROR.into()),
        }
    }
    Err(CLAUDE_ERROR.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::ready;

    #[test]
    fn hivectl_program_defaults_to_the_path_lookup() {
        assert_eq!(hivectl_program(None), "hivectl");
        assert_eq!(hivectl_program(Some("/opt/hive/hivectl")), "/opt/hive/hivectl");
    }

    #[tokio::test]
    async fn configured_path_reaches_capability_detection() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!(
            "forager-hivectl-path-{}-{}",
            std::process::id(),
            rand::random::<u64>()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("fake-hivectl");
        std::fs::write(
            &script,
            "#!/bin/sh\nprintf '{\"features\":[\"ai_login.claude\"]}'\n",
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

        // Another test forking while the script was still open for writing
        // can make the first exec fail with ETXTBSY ("text file busy"), so
        // give it a few tries before judging the path lookup.
        let mut supported = false;
        for _ in 0..20 {
            let capabilities = AuthCapabilities::detect_with(script.to_str()).await;
            if capabilities.supports("ai_login.claude") {
                supported = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(supported);
    }

    #[test]
    fn github_handoff_uses_stdin_and_requires_hivectl_confirmation() {
        let mut command = std::process::Command::new("sh");
        command.args([
            "-ec",
            r#"
              test "$*" = "contribute github-sign-in --stdin -o json"
              test "$(cat)" = "oauth-fixture"
              printf '{"ok":true}'
            "#,
            "hivectl",
        ]);
        assert!(store_github_sign_in(command, "oauth-fixture").is_ok());

        let mut command = std::process::Command::new("sh");
        command.args(["-c", r#"cat >&2; printf '{"ok":false}'"#]);
        let error = store_github_sign_in(command, "oauth-fixture").unwrap_err();
        assert_eq!(
            error.to_string(),
            "other: hivectl could not save the GitHub sign-in."
        );
    }

    #[test]
    fn finds_the_hivectl_config_dir_like_hivectl_does() {
        let home = Some(PathBuf::from("/home/fixture"));
        assert_eq!(
            contributor_config_dir(None, home.clone()),
            Some(PathBuf::from("/home/fixture/.config/hive"))
        );
        assert_eq!(
            contributor_config_dir(Some(OsString::new()), home.clone()),
            Some(PathBuf::from("/home/fixture/.config/hive"))
        );
        assert_eq!(
            contributor_config_dir(Some("/srv/hive-config".into()), home),
            Some(PathBuf::from("/srv/hive-config"))
        );
        assert_eq!(contributor_config_dir(None, None), None);
    }

    #[test]
    fn recognizes_a_github_sign_in_stored_by_hivectl() {
        let dir = std::env::temp_dir().join(format!(
            "forager-github-sign-in-{}-{}",
            std::process::id(),
            rand::random::<u64>()
        ));
        std::fs::create_dir_all(dir.join("gh")).unwrap();
        assert!(!github_sign_in_stored_in(&dir));

        std::fs::write(dir.join("gh").join("hosts.yml"), "github.com: {}\n").unwrap();
        assert!(github_sign_in_stored_in(&dir));

        std::fs::remove_dir_all(&dir).unwrap();
        assert!(!github_sign_in_stored_in(&dir));
    }

    #[test]
    fn reads_both_capability_formats_and_honors_unavailable_tools() {
        let capabilities: AuthCapabilities = serde_json::from_str(
            r#"{"features":["github.sign_in_stdin",{"name":"ai_login.claude","available":false}]}"#,
        )
        .unwrap();
        assert!(capabilities.supports("github.sign_in_stdin"));
        assert!(!capabilities.supports("ai_login.claude"));
    }

    #[tokio::test]
    async fn claude_handoff_opens_the_browser_and_pipes_the_code() {
        let mut command = Command::new("sh");
        command.args([
            "-ec",
            r#"
              printf '%s\n' '{"schema":"hive.ai_login/v1","event":"open_url","url":"https://claude.ai/oauth/authorize?state=fixture"}'
              printf '%s\n' '{"event":"need_code"}'
              read -r code
              test "$code" = "claude-fixture"
              printf '%s\n' '{"event":"done","ok":true}'
            "#,
        ]);
        drive_claude_login(
            command,
            |url| {
                assert_eq!(url, "https://claude.ai/oauth/authorize?state=fixture");
                Ok(())
            },
            || ready(Some("claude-fixture".into())),
        )
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn claude_rejects_an_unexpected_browser_origin() {
        let mut command = Command::new("sh");
        command.args([
            "-ec",
            r#"printf '%s\n' '{"schema":"hive.ai_login/v1","event":"open_url","url":"https://claude.ai.example.com/oauth/authorize"}'"#,
        ]);
        let result = drive_claude_login(
            command,
            |_| panic!("unexpected browser launch"),
            || ready(None),
        )
        .await;
        assert_eq!(result, Err(CLAUDE_ERROR.into()));
    }

    /// `hivectl capabilities -o json` on a host without the claude CLI: the
    /// feature is in `features`, and `feature_availability` says it cannot run.
    #[test]
    fn honors_hivectl_feature_availability_report() {
        let capabilities: AuthCapabilities = serde_json::from_str(
            r#"{"schema":"hive.capabilities/v1","hivectl_version":"6.265.0","schemas":{"hive.profiles":1},
                "features":["ai_login.claude","github.sign_in_stdin","profiles.preserve_unknown"],
                "feature_availability":[{"name":"ai_login.claude","available":false,
                  "detail":"claude CLI not found on PATH; install Claude Code"}]}"#,
        )
        .unwrap();
        assert!(!capabilities.supports("ai_login.claude"));
        assert!(capabilities.supports("github.sign_in_stdin"));

        let capabilities: AuthCapabilities = serde_json::from_str(
            r#"{"features":["ai_login.claude"],
                "feature_availability":[{"name":"ai_login.claude","available":true}]}"#,
        )
        .unwrap();
        assert!(capabilities.supports("ai_login.claude"));
    }

    #[tokio::test]
    async fn claude_failure_shows_hivectl_reason() {
        let mut command = Command::new("sh");
        command.args([
            "-c",
            r#"printf '%s\n' '{"schema":"hive.ai_login/v1","event":"done","ok":false,"error":"the claude CLI was not found on PATH; install Claude Code"}'; exit 1"#,
        ]);
        let result = drive_claude_login(
            command,
            |_| panic!("unexpected browser launch"),
            || ready(None),
        )
        .await;
        assert_eq!(
            result,
            Err("Claude Code sign-in failed: the claude CLI was not found on PATH; install Claude Code".into())
        );

        assert_eq!(claude_failure(None), CLAUDE_ERROR);
        assert_eq!(claude_failure(Some(" \n".into())), CLAUDE_ERROR);
    }
}
