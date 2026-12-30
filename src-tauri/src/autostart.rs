//! Autostart management for "start at login" feature.
//!
//! Outside the Flatpak sandbox the classic XDG autostart entry is written:
//! the desktop session reads `~/.config/autostart`, and the executable is
//! where it always is. Inside the sandbox neither holds — the config
//! directory is private to the app (`~/.var/app/...`), which the host
//! session never reads, and the executable lives under `/app`, which does
//! not exist on the host — so the Background portal is asked instead. The
//! portal runs on the host and writes the entry there itself, with an
//! `Exec` it builds from the commandline below, which starts the app
//! through `flatpak run`. The manifest grants the portal's bus name and
//! docs/permissions.md documents it (issue #214).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use anyhow::{Result, anyhow};
use forager_core::host::in_flatpak;
use forager_core::protocol::Command;
use forager_core::service::client::send_command_in;
use forager_core::service::socket::default_dir;
use forager_core::settings::load_settings;
use futures_util::StreamExt;

/// The portal service on the session bus, the interface it is asked
/// through and the one it answers through.
const PORTAL_SERVICE: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const BACKGROUND_INTERFACE: &str = "org.freedesktop.portal.Background";
const REQUEST_INTERFACE: &str = "org.freedesktop.portal.Request";

/// The command the portal starts at login. The first word is the Flatpak's
/// `command:` (flatpak/io.github.hivecommons.Forager.yml); from it and the
/// app's own id the portal builds the host-side Exec
/// `flatpak run --command=forager io.github.hivecommons.Forager --service`,
/// a command line that exists outside the sandbox, unlike the sandbox's
/// own binary path. scripts/check-flatpak-permissions.sh holds the first
/// word to the manifest's `command:`.
const AUTOSTART_COMMAND: [&str; 2] = ["forager", "--service"];

/// What the portal is told the request is for; a desktop that asks before
/// allowing a background start shows it.
const AUTOSTART_REASON: &str = "start the Forager background service when you log in";

/// How long to wait for the portal's answer. A desktop may ask the user
/// before answering, so this waits far longer than a round trip.
const PORTAL_ANSWER_TIMEOUT: Duration = Duration::from_secs(5 * 60);

/// Path to the autostart desktop entry outside the sandbox.
fn autostart_path() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("autostart")
        .join("forager.desktop")
}

/// The XDG autostart entry that runs `exe` as the background service.
fn desktop_entry(exe: &Path) -> String {
    format!(
        r#"[Desktop Entry]
Type=Application
Name=Forager
Exec={} --service
Hidden=false
NoDisplay=true
X-GNOME-Autostart-enabled=true
"#,
        exe.display()
    )
}

/// Enable or disable autostart. The choice is saved through the service
/// first — it is the only writer of the settings file, which it caches at
/// its start and writes back whole on every change — and the desktop's own
/// record of it, the entry or the portal's, is applied only once the
/// service has confirmed the save.
pub async fn set_autostart(enabled: bool) -> Result<()> {
    remember_start_at_login(&default_dir(), enabled).await?;
    if in_flatpak() {
        set_autostart_portal(enabled).await
    } else {
        set_autostart_file(&autostart_path(), enabled).await
    }
}

/// Check if autostart is currently enabled.
///
/// Outside the sandbox the entry itself is the truth. Inside it the entry
/// lives on the host, where the sandbox cannot read it, so the choice the
/// portal granted is kept in the settings and read back here.
pub async fn is_autostart_enabled() -> bool {
    if in_flatpak() {
        load_settings()
            .map(|settings| settings.start_at_login)
            .unwrap_or(false)
    } else {
        autostart_path().exists()
    }
}

/// Write or remove the XDG autostart entry at `path`. The path is given so
/// the entry can be tested away from the user's real autostart directory.
async fn set_autostart_file(path: &Path, enabled: bool) -> Result<()> {
    if enabled {
        let exe = std::env::current_exe()?;
        if let Some(parent) = path.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        tokio::fs::write(path, desktop_entry(&exe)).await?;
    } else {
        let _ = tokio::fs::remove_file(path).await;
    }
    Ok(())
}

/// Ask the Background portal to enable or disable autostart. The portal,
/// running on the host, is the only side that can write an entry the host
/// session reads; the choice itself is kept in the settings, the sandbox's
/// only record of it, saved through the service before the portal is
/// asked.
async fn set_autostart_portal(enabled: bool) -> Result<()> {
    let connection = zbus::Connection::session().await?;
    let unique_name = connection
        .unique_name()
        .ok_or_else(|| anyhow!("the session bus gave this connection no name"))?
        .to_string();
    let token = handle_token();
    let expected = request_path(&unique_name, &token);

    // Listen for the answer before asking: the portal may answer before
    // the request call returns.
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface(REQUEST_INTERFACE)
        .member("Response")
        .path(expected.as_str())
        .build()?;
    let mut answers = zbus::MessageStream::for_match_rule(rule, &connection, None).await?;

    let reply = connection
        .call_method(
            Some(PORTAL_SERVICE),
            PORTAL_PATH,
            Some(BACKGROUND_INTERFACE),
            "RequestBackground",
            &("", background_options(token, enabled)),
        )
        .await?;
    let handle: zbus::zvariant::OwnedObjectPath = reply.body().deserialize()?;
    if handle.as_str() != expected {
        anyhow::bail!(
            "the Background portal answers on {}, where {} was expected",
            handle.as_str(),
            expected
        );
    }

    let answer = tokio::time::timeout(PORTAL_ANSWER_TIMEOUT, answers.next())
        .await
        .map_err(|_| anyhow!("the Background portal did not answer"))?
        .ok_or_else(|| anyhow!("the Background portal's answer stream ended"))?
        .map_err(|e| anyhow!("the Background portal's answer could not be read: {}", e))?;
    let (code, results): (u32, HashMap<String, zbus::zvariant::OwnedValue>) =
        answer.body().deserialize()?;
    if code != 0 {
        anyhow::bail!("the desktop did not allow the change (portal response {})", code);
    }
    let autostart = results
        .get("autostart")
        .ok_or_else(|| anyhow!("the portal's answer said nothing about autostart"))?;
    let autostart = bool::try_from(autostart)
        .map_err(|e| anyhow!("the portal's autostart answer was not a boolean: {}", e))?;
    if autostart != enabled {
        anyhow::bail!(
            "the portal reported autostart {}, not {}",
            if autostart { "enabled" } else { "disabled" },
            if enabled { "enabled" } else { "disabled" }
        );
    }

    Ok(())
}

/// The options handed to the portal's RequestBackground call. Pure, so
/// what is asked for can be checked without a session bus.
fn background_options(
    token: String,
    enabled: bool,
) -> HashMap<&'static str, zbus::zvariant::Value<'static>> {
    let mut options = HashMap::new();
    options.insert("handle_token", zbus::zvariant::Value::from(token));
    options.insert("reason", zbus::zvariant::Value::from(AUTOSTART_REASON));
    options.insert("autostart", zbus::zvariant::Value::from(enabled));
    options.insert(
        "commandline",
        zbus::zvariant::Value::from(AUTOSTART_COMMAND.to_vec()),
    );
    options
}

/// The object path the portal will answer on for `token`. The portal
/// documents its handles as
/// /org/freedesktop/portal/desktop/request/SENDER/TOKEN, where SENDER is
/// the caller's unique name with the leading ':' removed and every '.'
/// replaced by '_'. Knowing the path ahead of the call is what makes
/// listening before asking possible.
fn request_path(unique_name: &str, token: &str) -> String {
    let sender = unique_name.trim_start_matches(':').replace('.', "_");
    format!("{PORTAL_PATH}/request/{sender}/{token}")
}

/// A fresh handle token, so no two requests share an answer path.
fn handle_token() -> String {
    static REQUESTS: AtomicU32 = AtomicU32::new(0);
    format!("forager_autostart_{}", REQUESTS.fetch_add(1, Ordering::Relaxed))
}

/// Keep the granted choice in the settings by asking the service over its
/// socket: the service is the only writer of the settings file, which it
/// caches at its start and writes back whole on every change, so a file
/// written here would be reverted by the next change made from that cache.
/// `is_autostart_enabled` reads the choice back, the entry itself being on
/// the host, out of the sandbox's reach. The directory is given so the ask
/// can be tested away from the user's real service socket.
async fn remember_start_at_login(dir: &Path, enabled: bool) -> Result<()> {
    let ask = Command::UpdateSettings {
        quota_reserve_percent: None,
        start_at_login: Some(enabled),
        skin: None,
    };
    send_command_in(dir, ask).await.map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_desktop_entry_runs_the_service() {
        let entry = desktop_entry(Path::new("/opt/forager/bin/forager"));
        assert!(entry.contains("Exec=/opt/forager/bin/forager --service\n"));
    }

    #[test]
    fn the_portal_commandline_names_no_path_of_the_sandbox() {
        // The portal builds the host's Exec from this commandline; an
        // absolute path would be the sandbox's, where the host has no such
        // file. The first word is the Flatpak's `command:`, which
        // scripts/check-flatpak-permissions.sh holds to the manifest.
        assert_eq!(AUTOSTART_COMMAND.first(), Some(&"forager"));
        assert!(AUTOSTART_COMMAND.contains(&"--service"));
        assert!(AUTOSTART_COMMAND.iter().all(|word| !word.starts_with('/')));
    }

    #[test]
    fn the_portal_options_carry_the_service_commandline() {
        use zbus::zvariant::Value;

        let options = background_options("token".to_string(), true);
        match options.get("handle_token") {
            Some(Value::Str(token)) => assert_eq!(token.as_str(), "token"),
            _ => panic!("the handle token must be a string"),
        }
        match options.get("autostart") {
            Some(Value::Bool(value)) => assert!(value),
            _ => panic!("the autostart option must be a boolean"),
        }
        let commandline = match options.get("commandline") {
            Some(Value::Array(words)) => words
                .iter()
                .map(|word| match word {
                    Value::Str(word) => word.to_string(),
                    _ => panic!("the commandline must be made of strings"),
                })
                .collect::<Vec<_>>(),
            _ => panic!("the commandline option must be an array of strings"),
        };
        assert_eq!(commandline, ["forager", "--service"]);
    }

    #[test]
    fn the_request_path_follows_the_portal_s_handle_rule() {
        assert_eq!(
            request_path(":1.42", "token"),
            "/org/freedesktop/portal/desktop/request/1_42/token"
        );
    }

    #[test]
    fn no_two_requests_share_an_answer_path() {
        assert_ne!(handle_token(), handle_token());
    }

    #[tokio::test]
    async fn the_entry_roundtrips_through_a_directory_of_its_own() {
        // A path of its own: the real one is the user's autostart
        // directory, which a test must not touch.
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("forager.desktop");
        set_autostart_file(&path, true).await.unwrap();
        assert!(path.exists());
        set_autostart_file(&path, false).await.unwrap();
        assert!(!path.exists());
    }

    #[tokio::test]
    async fn the_choice_is_saved_through_the_service_alone() {
        // A service of its own, in a directory of its own: the real one is
        // the user's, and so are the settings it owns.
        use forager_core::protocol::AuthToken;
        use forager_core::service::ServiceOptions;
        use forager_core::service::socket::SocketConfig;
        let directory = tempfile::tempdir().unwrap();
        let settings = directory.path().join("settings.json");
        std::fs::write(
            &settings,
            r#"{"start_at_login": false, "quota_reserve_percent": 20}"#,
        )
        .unwrap();
        let service = forager_core::service::ForagerService::start_with(
            SocketConfig::in_dir(directory.path(), AuthToken::new()),
            ServiceOptions { hive: None, settings_file: Some(settings.clone()) },
        )
        .await
        .unwrap();
        remember_start_at_login(directory.path(), true).await.unwrap();
        let saved: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&settings).unwrap()).unwrap();
        assert_eq!(saved["start_at_login"], serde_json::json!(true));
        service.shutdown().await.unwrap();
    }
}
