//! The windows that show a relay's live session, one for each relay.
//!
//! What a session shows is written by an AI at work on other people's
//! repositories, so these windows are kept apart: they may call the commands in
//! [`OWN_COMMANDS`] and no other, they have no permission for Tauri's own
//! commands or its plugins (`capabilities/session.json`), and which relay a
//! window shows is decided here, by its label, never by the page. Nothing of a
//! session is logged or saved.

use crate::core::{
    join::validate_hive_name,
    session::{Control, PATIENCE, RENEW, Session, Snapshot, Watch},
    state::{ForagerState, RelayStatus, RelayView},
};
use crate::service::get_service_state;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;
use tauri::ipc::Invoke;
use tauri::{
    AppHandle, Manager, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent, Wry,
};
use tokio::time::Instant;

/// The start of the label of every session window.
const LABEL: &str = "session-";

/// The commands a session window may call. No other window may call them.
const OWN_COMMANDS: [&str; 1] = ["session_view"];

/// Whether the window `label` may call the app's command `command`.
fn may_call(label: &str, command: &str) -> bool {
    label.starts_with(LABEL) == OWN_COMMANDS.contains(&command)
}

/// The app's commands `handler`, with those of session windows kept apart.
pub fn kept_apart(
    handler: impl Fn(Invoke<Wry>) -> bool + Send + Sync + 'static,
) -> impl Fn(Invoke<Wry>) -> bool + Send + Sync + 'static {
    move |invoke| {
        if may_call(invoke.message.webview_ref().label(), invoke.message.command()) {
            return handler(invoke);
        }
        invoke.resolver.reject("This window may not do that.");
        true
    }
}

/// The label of the window for `relay`. hivectl's names are the same in
/// capitals and small letters; a label cannot have the "." of a name, and a
/// name cannot have a ":".
fn label(relay: &str) -> String {
    format!("{LABEL}{}", relay.to_ascii_lowercase().replace('.', ":"))
}

/// The open session windows, by label.
#[derive(Default)]
pub struct Sessions(Mutex<HashMap<String, Arc<Watched>>>);

/// The relay a window shows, and the command that reads its session while it
/// can be read. One snapshot at a time.
struct Watched {
    relay: String,
    watch: tokio::sync::Mutex<Option<Watch>>,
    control: tokio::sync::Mutex<Held>,
}

/// Does nothing yet.
const FORGOTTEN: Duration = Duration::from_secs(10 * 60);

#[derive(Default)]
enum Held {
    #[default]
    No,
    Yes(Control, Instant),
}

#[derive(Debug, PartialEq)]
enum End {
    Forgotten,
    Lost,
}

impl Watched {
    async fn end_when_forgotten(_this: Weak<Watched>, _after: Duration) {}

    async fn held(&self, _runs: bool) -> (bool, Option<End>) {
        (true, None)
    }
}

/// The relay `name` in the service's state, when it runs: the hive's own or
/// one beside it.
fn running<'a>(state: &'a ForagerState, name: &str) -> Option<&'a RelayView> {
    let own = state
        .hive
        .as_ref()
        .is_some_and(|hive| hive.hive_name.eq_ignore_ascii_case(name));
    let relay = if own {
        state.relay.as_ref()
    } else {
        state
            .relays
            .iter()
            .find(|row| row.name.eq_ignore_ascii_case(name))
            .and_then(|row| row.relay.as_ref())
    };
    relay.filter(|relay| relay.status != RelayStatus::Stopped)
}

/// What a session window shows.
#[derive(serde::Serialize)]
pub struct SessionView {
    relay: String,
    /// The container runtime, while the relay runs.
    isolation: Option<String>,
    state: Seen,
    snapshot: Option<Snapshot>,
}

#[derive(serde::Serialize, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Seen {
    /// `snapshot` is the session now.
    Live,
    /// The relay does not run.
    Stopped,
    /// The relay runs where Forager cannot look: in a krun microVM.
    Closed,
    /// The session gave no answer this time.
    NoAnswer,
}

/// Open the window with the session of `relay`, or of the hive's own relay, or
/// bring it to the front when it is open.
#[tauri::command]
pub async fn open_session(
    app: AppHandle,
    sessions: State<'_, Sessions>,
    relay: Option<String>,
) -> Result<(), String> {
    let state = get_service_state().await?;
    let relay = relay
        .or_else(|| state.hive.as_ref().map(|hive| hive.hive_name.clone()))
        .ok_or("No hive is chosen.")?;
    validate_hive_name(&relay).map_err(|e| e.to_string())?;
    let label = label(&relay);
    if let Some(window) = app.get_webview_window(&label) {
        let _ = window.unminimize();
        let _ = window.show();
        return window
            .set_focus()
            .map_err(|e| format!("Failed to focus the session window: {e}"));
    }
    if running(&state, &relay).is_none() {
        return Err(format!("{relay} is not running."));
    }

    let watched = Watched {
        relay: relay.clone(),
        watch: Default::default(),
        control: Default::default(),
    };
    sessions
        .0
        .lock()
        .unwrap()
        .insert(label.clone(), Arc::new(watched));
    let window =
        WebviewWindowBuilder::new(&app, &label, WebviewUrl::App("session.html".into()))
            .title(format!("Forager: Session of {relay}"))
            .inner_size(1200.0, 720.0)
            .min_inner_size(600.0, 400.0)
            .resizable(true)
            // The window shows its own page and nothing else.
            .on_navigation(|url| url.scheme() == "tauri" && url.path() == "/session.html")
            .build();
    let window = window.map_err(|e| {
        sessions.0.lock().unwrap().remove(&label);
        format!("Failed to open the session window: {e}")
    })?;
    window.on_window_event(move |event| {
        if matches!(event, WindowEvent::Destroyed) {
            // Ends the command that reads the session.
            app.state::<Sessions>().0.lock().unwrap().remove(&label);
        }
    });
    Ok(())
}

/// What the session of the calling window's relay shows now.
#[tauri::command]
pub async fn session_view(
    window: WebviewWindow,
    sessions: State<'_, Sessions>,
) -> Result<SessionView, String> {
    let watched = sessions.0.lock().unwrap().get(window.label()).cloned();
    let watched = watched.ok_or("This window has no session.")?;
    let mut watch = watched.watch.lock().await;
    let state = get_service_state().await?;
    let relay = running(&state, &watched.relay);
    let isolation = relay.map(|relay| relay.isolation.clone());
    let session = isolation
        .as_deref()
        .map(|isolation| Session::of(&watched.relay, isolation));
    let (seen, snapshot) = match session {
        None => (Seen::Stopped, None),
        Some(None) => (Seen::Closed, None),
        Some(Some(session)) => {
            if watch.is_none() {
                *watch = Watch::start(session.watch_command()).ok();
            }
            let snapshot = match watch.as_mut() {
                Some(watch) => watch.snapshot(PATIENCE).await,
                None => None,
            };
            let seen = if snapshot.is_some() {
                Seen::Live
            } else {
                Seen::NoAnswer
            };
            (seen, snapshot)
        }
    };
    if snapshot.is_none() {
        *watch = None;
    }
    Ok(SessionView {
        relay: watched.relay.clone(),
        isolation,
        state: seen,
        snapshot,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::service::state_machine::ServiceStateMachine;

    #[test]
    fn a_session_window_may_only_look_and_no_other_window_may() {
        for window in ["session-bees", "session-bees:2"] {
            for command in ["session_view", "take_control", "session_keys", "let_go"] {
                assert!(may_call(window, command), "{window}: {command}");
            }
            for command in ["quit_forager", "start_contributing", "get_state", "open_session", ""] {
                assert!(!may_call(window, command), "{window}: {command}");
            }
        }
        for window in ["main", "help", "permissions"] {
            assert!(may_call(window, "quit_forager"), "{window}");
            for command in ["session_view", "take_control", "session_keys", "let_go"] {
                assert!(!may_call(window, command), "{window}: {command}");
            }
        }
    }

    #[test]
    fn a_session_window_has_no_permission_for_tauri_or_its_plugins() {
        let read = |text: &str| serde_json::from_str::<serde_json::Value>(text).unwrap();
        let session = read(include_str!("../capabilities/session.json"));
        assert_eq!(session["windows"], serde_json::json!(["session-*"]));
        assert_eq!(session["permissions"], serde_json::json!([]));
        let default = read(include_str!("../capabilities/default.json"));
        assert_eq!(default["windows"], serde_json::json!(["main"]));
    }

    #[test]
    fn each_relay_has_one_window() {
        assert_eq!(label("Bees"), "session-bees");
        assert_eq!(label("bees.2"), "session-bees:2");
        assert_ne!(label("bees.2"), label("bees-2"));
    }

    #[test]
    fn only_a_running_relay_has_a_session() {
        let relay = |status: &str, isolation: &str| {
            serde_json::json!({
                "hive_name": "https://bees.example", "status": status,
                "isolation": isolation, "version": "6.0.0"
            })
        };
        let row = |name: &str, relay: serde_json::Value| {
            serde_json::json!({
                "name": name, "mode": "Idle", "relay": relay,
                "task": null, "reason": null, "quota": null
            })
        };
        let state = |own: serde_json::Value| -> ForagerState {
            let mut state =
                serde_json::to_value(ServiceStateMachine::initial_state()).unwrap();
            state["hive"] = serde_json::json!({
                "hub_url": "https://bees.example", "hive_name": "Bees",
                "description": null, "open_work_count": 0
            });
            state["relay"] = own;
            state["relays"] = serde_json::json!([
                row("Bees", relay("working", "podman")),
                row("docs", relay("ready", "docker")),
                row("old", relay("stopped", "docker")),
            ]);
            serde_json::from_value(state).unwrap()
        };
        let isolation = |state: &ForagerState, name: &str| {
            running(state, name).map(|relay| relay.isolation.clone())
        };
        let runs = state(relay("working", "podman"));
        assert_eq!(isolation(&runs, "bees").as_deref(), Some("podman"));
        assert_eq!(isolation(&runs, "docs").as_deref(), Some("docker"));
        assert_eq!(isolation(&runs, "old"), None);
        assert_eq!(isolation(&runs, "wasps"), None);
        assert_eq!(isolation(&state(serde_json::Value::Null), "bees"), None);
    }

    /// A window with control of a session that takes every key.
    async fn in_control() -> Arc<Watched> {
        let start = || {
            let mut command = std::process::Command::new("sh");
            let script = "echo '%session-changed $0 x'; while read -r _; do echo '%end 1 1 1'; done";
            command.args(["-c", script]);
            command
        };
        let line = Control::start(start, RENEW).await.expect("control");
        Arc::new(Watched {
            relay: "bees".into(),
            watch: Default::default(),
            control: tokio::sync::Mutex::new(Held::Yes(line, Instant::now())),
        })
    }

    #[tokio::test]
    async fn control_nobody_uses_ends_and_a_key_makes_it_last() {
        let after = Duration::from_millis(300);
        let window = in_control().await;
        assert_eq!(window.held(true).await, (true, None));
        let started = Instant::now();
        tokio::join!(Watched::end_when_forgotten(Arc::downgrade(&window), after), async {
            tokio::time::sleep(after / 3).await;
            if let Held::Yes(_, last) = &mut *window.control.lock().await {
                *last = Instant::now();
            }
        });
        assert!(started.elapsed() >= after + after / 3, "{:?}", started.elapsed());
        assert_eq!(window.held(true).await, (false, Some(End::Forgotten)));
        // It is said until the window takes control again.
        assert_eq!(window.held(true).await, (false, Some(End::Forgotten)));
    }

    #[tokio::test]
    async fn control_ends_with_the_relay_and_with_the_window() {
        let window = in_control().await;
        assert_eq!(window.held(false).await, (false, Some(End::Lost)));

        let window = in_control().await;
        let forgotten = Watched::end_when_forgotten(Arc::downgrade(&window), FORGOTTEN);
        drop(window);
        // Returns at once: it does not keep the window's control.
        forgotten.await;
    }
}
