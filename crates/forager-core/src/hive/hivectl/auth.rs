//! Contributor sign-in commands. Child output is never included in errors,
//! except the fixed `error` summary hivectl's `ai-login` stream ends with
//! and what hivectl prints on stderr when it refuses a GitHub sign-in.

use crate::hive::HiveError;
use reqwest::Url;
use serde::Deserialize;
use std::collections::HashMap;
use std::ffi::OsString;
use std::future::Future;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::time::timeout;

const CLAUDE_SCHEMA: &str = "hive.ai_login/v1";
/// Where GitHub says whose token it is sent.
const GITHUB_USER: &str = "https://api.github.com/user";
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
        Command::from(crate::host::command(hivectl_program(hivectl_path)))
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

#[derive(Debug, PartialEq, Eq)]
pub enum GitHubStatus {
    SignedIn,
    SignedOut,
    StoredSignInUnverified,
}

/// Whose GitHub sign-in the contributor's relays use. It has no `Debug`, so
/// that the login is not logged by accident.
#[derive(PartialEq, Eq)]
pub enum GitHubLogin {
    SignedIn(String),
    SignedOut,
    /// There is a stored sign-in that GitHub did not confirm.
    Unverified,
}

/// `gh` with the token variables dropped. `env -u` does it on the host too.
pub(crate) fn gh_command() -> std::process::Command {
    let mut gh = crate::host::command("env");
    gh.args(["-u", "GH_TOKEN", "-u", "GITHUB_TOKEN", "gh"]);
    gh
}

/// `gh api user`, for the login.
fn gh_user_command() -> std::process::Command {
    let mut gh = gh_command();
    gh.args(["api", "user", "--hostname", "github.com", "--jq", ".login"]);
    gh
}

/// Mirror hivectl's contributor login until it exposes a read-only status
/// command. A stored credential takes precedence even when it is unusable.
pub async fn github_status() -> GitHubStatus {
    let (config_dir, gh) = sign_in_sources();
    github_status_with(config_dir.as_deref(), gh, GITHUB_USER).await
}

/// The login of the sign-in that [`github_status`] checks.
pub async fn github_login() -> GitHubLogin {
    let (config_dir, gh) = sign_in_sources();
    github_login_with(config_dir.as_deref(), gh, GITHUB_USER).await
}

/// Where a sign-in can be: hivectl's configuration directory, and what `gh`
/// answers.
fn sign_in_sources() -> (Option<PathBuf>, Command) {
    let config_dir = contributor_config_dir(
        std::env::var_os("HIVE_CONTRIBUTOR_CONFIG_DIR"),
        std::env::var_os("HOME")
            .filter(|home| !home.is_empty())
            .map(PathBuf::from),
    );
    // `env -u` drops the tokens on the host too: inside Flatpak the host
    // command gets the session's environment, not Forager's.
    (config_dir, Command::from(gh_user_command()))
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

/// The command that prints the stored sign-in file `path` on the host, when
/// the file has to be read there. Inside the Flatpak sandbox a `~/.config/hive`
/// that the host created after Forager started is not visible, so the file is
/// read with `cat` on the host. Outside Flatpak there is no such command.
fn hosts_file_command(path: &Path, in_flatpak: bool) -> Option<std::process::Command> {
    if !in_flatpak {
        return None;
    }
    let mut cat = crate::host::command_for(std::ffi::OsStr::new("cat"), true);
    cat.arg(path);
    Some(cat)
}

/// The bytes of the stored sign-in file `path`: printed by `host_cat` when
/// there is one, read directly otherwise. A host command that exits with an
/// error means the file is not there (`NotFound`). One that cannot be started,
/// or does not finish in 10 seconds, means the file could not be read.
async fn read_hosts_file(
    path: &Path,
    host_cat: Option<std::process::Command>,
) -> std::io::Result<Vec<u8>> {
    let Some(cat) = host_cat else {
        return tokio::fs::read(path).await;
    };
    let mut cat = Command::from(cat);
    match timeout(Duration::from_secs(10), cat.kill_on_drop(true).output()).await {
        Ok(Ok(output)) if output.status.success() => Ok(output.stdout),
        Ok(Ok(_)) => Err(ErrorKind::NotFound.into()),
        Ok(Err(error)) => Err(std::io::Error::other(error)),
        Err(_) => Err(ErrorKind::TimedOut.into()),
    }
}

async fn github_status_with(
    config_dir: Option<&Path>,
    gh: Command,
    user_url: &str,
) -> GitHubStatus {
    match github_login_with(config_dir, gh, user_url).await {
        GitHubLogin::SignedIn(_) => GitHubStatus::SignedIn,
        GitHubLogin::SignedOut => GitHubStatus::SignedOut,
        GitHubLogin::Unverified => GitHubStatus::StoredSignInUnverified,
    }
}

pub(in crate::hive) async fn github_login_with(
    config_dir: Option<&Path>,
    mut gh: Command,
    user_url: &str,
) -> GitHubLogin {
    if let Some(dir) = config_dir {
        let hosts = dir.join("gh").join("hosts.yml");
        let host_cat = hosts_file_command(&hosts, crate::host::in_flatpak());
        match read_hosts_file(&hosts, host_cat).await {
            Ok(data) => {
                return match verify_stored_github_sign_in(&data, user_url).await {
                    Some(login) => GitHubLogin::SignedIn(login),
                    None => GitHubLogin::Unverified,
                };
            }
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(_) => return GitHubLogin::Unverified,
        }
    }

    match timeout(Duration::from_secs(10), gh.kill_on_drop(true).output()).await {
        Ok(Ok(output)) if output.status.success() => {
            match String::from_utf8_lossy(&output.stdout).trim() {
                "" => GitHubLogin::SignedOut,
                login => GitHubLogin::SignedIn(login.to_string()),
            }
        }
        _ => GitHubLogin::SignedOut,
    }
}

#[derive(Deserialize)]
struct GitHubHost {
    user: Option<String>,
    oauth_token: Option<String>,
    users: Option<HashMap<String, GitHubHostUser>>,
}

#[derive(Deserialize)]
struct GitHubHostUser {
    oauth_token: Option<String>,
}

impl GitHubHost {
    fn token(&self) -> Option<&str> {
        fn usable(token: &Option<String>) -> Option<&str> {
            token
                .as_deref()
                .map(str::trim)
                .filter(|token| !token.is_empty())
        }
        usable(&self.oauth_token).or_else(|| {
            let user = self.users.as_ref()?.get(self.user.as_deref()?)?;
            usable(&user.oauth_token)
        })
    }
}

/// How a request Forager makes itself is signed in: the sign-in that
/// [`github_login`] names. It has no `Debug`, so that no log line can have it.
pub(crate) enum Credential {
    /// The token hivectl keeps.
    Token(String),
    /// The GitHub CLI's own sign-in: `gh` makes the request, and Forager never
    /// has the token.
    Gh,
}

/// The sign-in for a request to GitHub, and the login the stored one is saved
/// under. GitHub is not asked.
pub(crate) async fn credential() -> (Option<Credential>, Option<String>) {
    let (config_dir, _) = sign_in_sources();
    credential_in(config_dir.as_deref()).await
}

pub(crate) async fn credential_in(
    config_dir: Option<&Path>,
) -> (Option<Credential>, Option<String>) {
    let Some(dir) = config_dir else {
        return (Some(Credential::Gh), None);
    };
    let hosts = dir.join("gh").join("hosts.yml");
    let host_cat = hosts_file_command(&hosts, crate::host::in_flatpak());
    let data = match read_hosts_file(&hosts, host_cat).await {
        Ok(data) => data,
        Err(error) if error.kind() == ErrorKind::NotFound => return (Some(Credential::Gh), None),
        Err(_) => return (None, None),
    };
    let hosts: Option<HashMap<String, GitHubHost>> = serde_yaml_ng::from_slice(&data).ok();
    let Some(host) = hosts.and_then(|mut hosts| hosts.remove("github.com")) else {
        return (None, None);
    };
    let token = host.token().map(|token| Credential::Token(token.into()));
    (token, host.user)
}

/// The login of the stored sign-in `data`, once GitHub confirms it and the
/// scopes hive work needs.
async fn verify_stored_github_sign_in(data: &[u8], user_url: &str) -> Option<String> {
    let hosts: HashMap<String, GitHubHost> = serde_yaml_ng::from_slice(data).ok()?;
    let host = hosts.get("github.com")?;
    let token = host.token()?;
    let response = reqwest::Client::builder()
        .user_agent("Forager")
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(15))
        .build()
        .ok()?
        .get(user_url)
        .bearer_auth(token)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send()
        .await
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    let scopes: Vec<_> = response
        .headers()
        .get("X-OAuth-Scopes")?
        .to_str()
        .ok()?
        .split(',')
        .map(str::trim)
        .collect();
    if !scopes.contains(&"repo")
        || !scopes
            .iter()
            .any(|scope| matches!(*scope, "read:org" | "write:org" | "admin:org"))
    {
        return None;
    }

    #[derive(Deserialize)]
    struct GitHubUser {
        login: String,
    }

    let user: GitHubUser = response.json().await.ok()?;
    Some(user.login.trim().to_string()).filter(|login| !login.is_empty())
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
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| HiveError::Other(format!("hivectl could not save the GitHub sign-in: {e}")))?;
    let written = child.stdin.take().unwrap().write_all(token.as_bytes());
    let output = child.wait_with_output().map_err(|_| failed())?;
    if !output.status.success() {
        // hivectl says on stderr why it refused. It never prints the token;
        // text that carries one anyway is not passed on.
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        if (!token.is_empty() && stderr.contains(token)) || super::contains_token(&stderr) {
            return Err(HiveError::TokenLeaked);
        }
        return Err(HiveError::HivectlFailed {
            command: "hivectl contribute github-sign-in --stdin".into(),
            code: output.status.code().unwrap_or(-1),
            stderr,
        });
    }
    let accepted = serde_json::from_slice::<Outcome>(&output.stdout).is_ok_and(|result| result.ok);
    if written.is_ok() && accepted {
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
    // Claude Code would open a page of its own with this program. That page
    // gives no code, so hivectl would wait for one for ever. `true` opens
    // nothing; Forager opens the page that has the code.
    let env = [("BROWSER", "true")];
    let program = hivectl_program(hivectl_path);
    let mut command = Command::from(crate::host::command_with_env(program, &env));
    command.args(["ai-login", "claude", "-o", "json"]);
    timeout(
        Duration::from_secs(600),
        drive_claude_login(command, open_browser, request_code),
    )
    .await
    .map_err(|_| "Claude Code sign-in timed out. Start sign-in again.".to_string())
    .and_then(|ended| ended)
    .inspect_err(|e| crate::signin::log_failure("Claude Code", e))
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
    #[test]
    fn gh_user_command_drops_the_token_variables() {
        let command = super::gh_user_command();
        let args: Vec<&str> = command.get_args().map(|a| a.to_str().unwrap()).collect();
        let tail = ["-u", "GH_TOKEN", "-u", "GITHUB_TOKEN", "gh", "api", "user"];
        assert!(args.windows(tail.len()).any(|w| w == tail), "{args:?}");
    }

    use super::*;
    use std::future::ready;

    #[test]
    fn hivectl_program_defaults_to_the_path_lookup() {
        assert_eq!(hivectl_program(None), "hivectl");
        assert_eq!(hivectl_program(Some("/opt/hive/hivectl")), "/opt/hive/hivectl");
    }

    #[tokio::test]
    async fn a_failed_claude_sign_in_is_logged() {
        crate::captured_log::start();

        let result = sign_in_claude_with(
            Some("/nonexistent/hivectl"),
            |_| Ok(()),
            || ready(None),
        )
        .await;

        assert_eq!(result, Err(CLAUDE_ERROR.into()));
        assert_eq!(
            crate::captured_log::take(&["sign-in"]),
            [format!("WARN Claude Code sign-in failed: {CLAUDE_ERROR}")]
        );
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

    /// hivectl says on stderr why it refused a sign-in. The contributor is
    /// shown that, and never the token.
    #[test]
    fn a_refused_github_handoff_reports_what_hivectl_said() {
        let mut command = std::process::Command::new("sh");
        command.args([
            "-c",
            "cat >/dev/null; echo 'Error: the GitHub token for octocat is missing the scope(s) read:org' >&2; exit 1",
        ]);
        let error = store_github_sign_in(command, "oauth-fixture").unwrap_err();
        assert!(
            error.to_string().contains("missing the scope(s) read:org"),
            "the cause hivectl printed is missing from the error: {error}"
        );

        // A refusal that echoes the token back is reported without it.
        let mut command = std::process::Command::new("sh");
        command.args(["-c", "cat >&2; exit 1"]);
        let error = store_github_sign_in(command, "oauth-fixture").unwrap_err();
        assert_eq!(error.to_string(), "token leaked in command line or output");

        // A hivectl that cannot be started says why.
        let command = std::process::Command::new("/nonexistent/forager-test/hivectl");
        let error = store_github_sign_in(command, "oauth-fixture").unwrap_err();
        assert!(error.to_string().contains("os error 2"), "{error}");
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

    #[tokio::test]
    async fn an_unusable_stored_sign_in_takes_precedence_over_gh() {
        let dir = tempfile::tempdir().unwrap();
        let gh = dir.path().join("gh");
        std::fs::create_dir(&gh).unwrap();
        let hosts = gh.join("hosts.yml");
        let check = || {
            let mut gh = Command::new("sh");
            gh.args(["-c", "echo octocat"]);
            github_status_with(Some(dir.path()), gh, "http://127.0.0.1:0/user")
        };

        assert_eq!(check().await, GitHubStatus::SignedIn);
        for data in ["github.com:\n  user: octocat\n", "github.com: [\n"] {
            std::fs::write(&hosts, data).unwrap();
            assert_eq!(check().await, GitHubStatus::StoredSignInUnverified);
        }
    }

    #[tokio::test]
    async fn verifies_both_stored_token_formats_and_rejects_revoked_or_under_scoped_tokens() {
        let dir = tempfile::tempdir().unwrap();
        let gh = dir.path().join("gh");
        std::fs::create_dir(&gh).unwrap();

        for (data, status, scopes, expected) in [
            (
                "github.com: {user: octocat, oauth_token: fixture-token}",
                "200 OK",
                "repo, read:org",
                GitHubStatus::SignedIn,
            ),
            (
                "github.com: {user: octocat, users: {octocat: {oauth_token: fixture-token}}}",
                "200 OK",
                "repo, write:org",
                GitHubStatus::SignedIn,
            ),
            (
                "github.com: {oauth_token: fixture-token}",
                "401 Unauthorized",
                "",
                GitHubStatus::StoredSignInUnverified,
            ),
            (
                "github.com: {oauth_token: fixture-token}",
                "200 OK",
                "repo",
                GitHubStatus::StoredSignInUnverified,
            ),
        ] {
            std::fs::write(gh.join("hosts.yml"), data).unwrap();
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}/user", listener.local_addr().unwrap());
            let server = async move {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut headers = BufReader::new(&mut stream).lines();
                assert_eq!(
                    headers.next_line().await.unwrap().unwrap(),
                    "GET /user HTTP/1.1"
                );
                let mut authorized = false;
                while let Some(header) = headers.next_line().await.unwrap() {
                    if header.is_empty() {
                        break;
                    }
                    authorized |= header == "authorization: Bearer fixture-token";
                }
                assert!(authorized);
                let body = r#"{"login":"octocat"}"#;
                stream
                    .write_all(
                        format!(
                            "HTTP/1.1 {status}\r\nX-OAuth-Scopes: {scopes}\r\nContent-Length: {}\r\n\r\n{body}",
                            body.len()
                        )
                        .as_bytes(),
                    )
                    .await
                    .unwrap();
            };
            let mut gh = Command::new("sh");
            gh.args(["-c", "echo octocat"]);
            let (actual, ()) = timeout(Duration::from_secs(5), async {
                tokio::join!(github_status_with(Some(dir.path()), gh, &url), server)
            })
            .await
            .unwrap();
            assert_eq!(actual, expected);
        }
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

    #[test]
    fn inside_flatpak_the_stored_sign_in_is_read_on_the_host() {
        let path = Path::new("/srv/hive/gh/hosts.yml");

        let command = hosts_file_command(path, true)
            .expect("inside Flatpak the stored sign-in must be read by a host command");
        assert_eq!(command.get_program(), "flatpak-spawn");
        let args: Vec<&str> = command.get_args().map(|a| a.to_str().unwrap()).collect();
        let expected = ["--host", "--watch-bus", "cat", "/srv/hive/gh/hosts.yml"];
        assert_eq!(args, expected);

        assert!(hosts_file_command(path, false).is_none());
    }

    #[tokio::test]
    async fn a_stored_sign_in_only_the_host_can_see_is_still_read() {
        fn text(read: std::io::Result<Vec<u8>>) -> Result<String, ErrorKind> {
            match read {
                Ok(data) => Ok(String::from_utf8(data).unwrap()),
                Err(error) => Err(error.kind()),
            }
        }
        fn host(script: &str) -> Option<std::process::Command> {
            let mut command = std::process::Command::new("sh");
            command.args(["-c", script]);
            Some(command)
        }
        let dir = tempfile::tempdir().unwrap();
        let hosts = dir.path().join("gh").join("hosts.yml");
        let stored = "github.com: {user: octocat}";

        // The sandbox cannot see the file, the host command can.
        let found = read_hosts_file(&hosts, host("printf 'github.com: {user: octocat}'")).await;
        assert_eq!(text(found), Ok(stored.to_string()));

        // The host command says the file is not there.
        let missing = read_hosts_file(&hosts, host("exit 1")).await;
        assert_eq!(text(missing), Err(ErrorKind::NotFound));

        // The host command could not be started: not the same as "not there".
        let no_program = std::process::Command::new(dir.path().join("no-such-program"));
        let unreadable = read_hosts_file(&hosts, Some(no_program)).await;
        assert_eq!(text(unreadable), Err(ErrorKind::Other));

        // Outside Flatpak there is no host command and the file is read directly.
        assert!(hosts_file_command(&hosts, false).is_none());
        let absent = read_hosts_file(&hosts, None).await;
        assert_eq!(text(absent), Err(ErrorKind::NotFound));
        std::fs::create_dir(dir.path().join("gh")).unwrap();
        std::fs::write(&hosts, stored).unwrap();
        let direct = read_hosts_file(&hosts, None).await;
        assert_eq!(text(direct), Ok(stored.to_string()));
    }
}
