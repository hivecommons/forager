//! The windows that show a relay's live session, one for each relay.
//!
//! What a session shows is written by an AI at work on other people's
//! repositories, so these windows are kept apart: they may call the commands in
//! [`OWN_COMMANDS`] and no other, they have no permission for Tauri's own
//! commands or its plugins (`capabilities/session.json`), and which relay a
//! window shows is decided here, by its label, never by the page. Nothing of a
//! session is logged or saved: only whether its command could be read at all,
//! never what it shows.

use crate::core::{
    join::validate_hive_name,
    session::{Control, MOST_KEYS, PATIENCE, RENEW, Session, Snapshot, Watch},
    settings::shown_name,
    state::{ForagerState, RelayStatus, RelayView},
};
use crate::service::get_service_state;
use std::collections::HashMap;
use std::sync::atomic::Ordering;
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
const OWN_COMMANDS: [&str; 4] = ["session_view", "take_control", "session_keys", "let_go"];

/// Control ends by itself after this long without a key: while it lasts the
/// relay leaves the AI's questions to the person who has it.
const FORGOTTEN: Duration = Duration::from_secs(10 * 60);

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

/// The title of the window for `relay`.
fn title(relay: &str) -> String {
    format!("Forager: Session of {}", shown_name(relay))
}

fn not_running(relay: &str) -> String {
    format!("{} is not running.", shown_name(relay))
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
    /// Whether the run's one warning has been said: the page asks for the
    /// session again and again, and a session that stays unreadable must not
    /// say why on every ask.
    warned: std::sync::atomic::AtomicBool,
}

/// Whether a window has control of its session.
#[derive(Default)]
enum Held {
    #[default]
    No,
    /// With the time of the last key.
    Yes(Control, Instant),
    /// It ended by itself, for lack of keys or with the session.
    Ended(End),
}

/// Why control ended by itself.
#[derive(serde::Serialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
enum End {
    Forgotten,
    Lost,
}

impl Watched {
    /// End control once no key came for `after`. Waits for that as long as
    /// the window has control, and keeps neither the window nor its session.
    async fn end_when_forgotten(this: Weak<Watched>, after: Duration) {
        loop {
            let Some(watched) = this.upgrade() else {
                return;
            };
            let until = {
                let mut control = watched.control.lock().await;
                let Held::Yes(_, last) = &*control else {
                    return;
                };
                let until = *last + after;
                if until <= Instant::now() {
                    *control = Held::Ended(End::Forgotten);
                    return;
                }
                until
            };
            drop(watched);
            tokio::time::sleep_until(until).await;
        }
    }

    /// Whether the window has control, and why it ended if it did by itself.
    async fn held(&self, runs: bool) -> (bool, Option<End>) {
        let mut control = self.control.lock().await;
        if let Held::Yes(line, _) = &mut *control {
            if runs && !line.ended() {
                return (true, None);
            }
            *control = Held::Ended(End::Lost);
        }
        match &*control {
            Held::Ended(end) => (false, Some(*end)),
            _ => (false, None),
        }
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
    /// Whether this window has control of the session.
    control: bool,
    /// Why its control ended by itself, until it is taken or given up again.
    ended: Option<End>,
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
    /// The relay runs, and its AI tool works without a screen.
    NoScreen,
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
        return Err(not_running(&relay));
    }

    let watched = Watched {
        relay: relay.clone(),
        watch: Default::default(),
        control: Default::default(),
        warned: Default::default(),
    };
    sessions
        .0
        .lock()
        .unwrap()
        .insert(label.clone(), Arc::new(watched));
    let window =
        WebviewWindowBuilder::new(&app, &label, WebviewUrl::App("session.html".into()))
            .title(title(&relay))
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
            // Ends the commands that read the session and control it.
            app.state::<Sessions>().0.lock().unwrap().remove(&label);
        }
    });
    Ok(())
}

/// The session of the window that calls.
fn of_window(window: &WebviewWindow, sessions: &Sessions) -> Result<Arc<Watched>, String> {
    let watched = sessions.0.lock().unwrap().get(window.label()).cloned();
    watched.ok_or_else(|| "This window has no session.".into())
}

/// Say why the session of `watched` cannot be read, once for a run of
/// failures: the page asks for the session again and again, and the log is
/// what a contributor's report carries, so the first failure names the relay
/// and the host-side cause — why the command could not be run or ended — and
/// the rest of the run is quiet. Never anything of what the session shows.
fn say_once(watched: &Watched, why: &str) {
    if !watched.warned.swap(true, Ordering::Relaxed) {
        tracing::warn!(
            "Cannot read the session of {}: {why}",
            shown_name(&watched.relay)
        );
    }
}

/// Take control of the session of the calling window's relay.
#[tauri::command]
pub async fn take_control(
    window: WebviewWindow,
    sessions: State<'_, Sessions>,
) -> Result<(), String> {
    let watched = of_window(&window, &sessions)?;
    let mut control = watched.control.lock().await;
    if matches!(*control, Held::Yes(..)) {
        return Ok(());
    }
    let state = get_service_state().await?;
    let relay = running(&state, &watched.relay)
        .ok_or_else(|| not_running(&watched.relay))?;
    let session = Session::of(&watched.relay, &relay.isolation)
        .ok_or("Forager cannot open this session.")?;
    let line = Control::start(move || session.control_command(), RENEW)
        .await
        .map_err(|why| {
            // The page says only that it did not work; the log carries the
            // cause, host-side facts only, for the report a contributor sends.
            tracing::warn!(
                "Cannot take control of the session of {}: {why}",
                shown_name(&watched.relay)
            );
            "The session did not answer."
        })?;
    *control = Held::Yes(line, Instant::now());
    tauri::async_runtime::spawn(Watched::end_when_forgotten(
        Arc::downgrade(&watched),
        FORGOTTEN,
    ));
    Ok(())
}

/// Type `keys` in the session of the calling window's relay, which the window
/// has taken control of.
#[tauri::command]
pub async fn session_keys(
    window: WebviewWindow,
    sessions: State<'_, Sessions>,
    keys: String,
) -> Result<(), String> {
    if keys.len() > MOST_KEYS {
        return Err("That is too much text at once.".into());
    }
    let watched = of_window(&window, &sessions)?;
    let mut control = watched.control.lock().await;
    let Held::Yes(line, last) = &mut *control else {
        return Err("This window is not in control.".into());
    };
    if !line.keys(keys.as_bytes()).await {
        *control = Held::Ended(End::Lost);
        return Err("The session did not take the keys.".into());
    }
    *last = Instant::now();
    Ok(())
}

/// Go back to watching the session of the calling window's relay.
#[tauri::command]
pub async fn let_go(window: WebviewWindow, sessions: State<'_, Sessions>) -> Result<(), String> {
    *of_window(&window, &sessions)?.control.lock().await = Held::No;
    Ok(())
}

/// What the session of the calling window's relay shows now.
#[tauri::command]
pub async fn session_view(
    window: WebviewWindow,
    sessions: State<'_, Sessions>,
) -> Result<SessionView, String> {
    let watched = of_window(&window, &sessions)?;
    let mut watch = watched.watch.lock().await;
    let state = get_service_state().await?;
    let relay = running(&state, &watched.relay);
    let isolation = relay.map(|relay| relay.isolation.clone());
    let session = isolation
        .as_deref()
        .map(|isolation| Session::of(&watched.relay, isolation));
    let (seen, snapshot) = match session {
        None => {
            // A relay that runs again is a new run of asking.
            watched.warned.store(false, Ordering::Relaxed);
            (Seen::Stopped, None)
        }
        Some(None) => (Seen::Closed, None),
        Some(Some(session)) => {
            if watch.is_none() {
                match Watch::start(session.watch_command()) {
                    Ok(started) => *watch = Some(started),
                    Err(e) => say_once(&watched, &e.to_string()),
                }
            }
            let snapshot = match watch.as_mut() {
                Some(watch) => watch.snapshot(PATIENCE).await,
                None => None,
            };
            if snapshot.is_some() {
                // The session answers again, so the next failure is another
                // run and is said again.
                watched.warned.store(false, Ordering::Relaxed);
            } else if let Some(why) = watch.as_ref().and_then(Watch::failure) {
                say_once(&watched, why);
            }
            let seen = if snapshot.is_some() {
                Seen::Live
            } else if watch.as_ref().is_some_and(Watch::no_screen) {
                Seen::NoScreen
            } else {
                Seen::NoAnswer
            };
            (seen, snapshot)
        }
    };
    if snapshot.is_none() && seen != Seen::NoScreen {
        *watch = None;
    }
    let (control, ended) = watched.held(isolation.is_some()).await;
    Ok(SessionView {
        relay: watched.relay.clone(),
        isolation,
        state: seen,
        snapshot,
        control,
        ended,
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
    fn a_session_window_names_a_copy_as_the_pages_do() {
        assert_eq!(title("bees.2"), "Forager: Session of bees 2");
        assert_eq!(not_running("bees.2"), "bees 2 is not running.");
        assert_eq!(title("bees"), "Forager: Session of bees");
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
            warned: Default::default(),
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
        // Let the ender reach its sleep, then drop the window: an ender that
        // held the window through its sleep would keep it alive for the delay.
        let probe = Arc::downgrade(&window);
        let ender = tokio::spawn(Watched::end_when_forgotten(probe.clone(), FORGOTTEN));
        tokio::time::sleep(Duration::from_millis(100)).await;
        drop(window);
        assert!(probe.upgrade().is_none(), "the ender kept the window alive");
        ender.abort();
        // A panic inside the ender is a failure; only the abort is expected.
        if let Err(e) = ender.await {
            assert!(e.is_cancelled(), "the ender panicked: {e}");
        }
    }
}
