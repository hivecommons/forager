//! The tabs that show a relay's live session, one for each relay.
//!
//! What a session shows is written by an AI at work on other people's
//! repositories, so these tabs are kept apart from Forager's other pages:
//! they are served on an origin of their own, `127.0.0.2`, and a tab there
//! may call the commands in [`OWN_COMMANDS`] and no other. Which relay a tab
//! shows is decided here, by the cookie the server gave it when it was
//! opened, never by the page: a session tab cannot reach another relay's
//! session, nor any command of the pages, whatever may come to run in it.
//! Nothing of a session is logged or saved: only whether its command could be
//! read at all, never what it shows.
//!
//! The reading and controlling of a session is `forager-core`'s, as the
//! window's `src-tauri/src/session.rs` uses it; only the window itself is
//! replaced, by a tab.

use crate::commands::Action;
use crate::server::App;
use forager_core::join::validate_hive_name;
use forager_core::service::get_service_state;
use forager_core::session::{Control, MOST_KEYS, PATIENCE, RENEW, Session, Snapshot, Watch};
use forager_core::settings::shown_name;
use forager_core::state::{ForagerState, RelayStatus, RelayView};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::time::Instant;

/// The commands a session tab may call. No other tab may call them, and a
/// session tab may call no other command.
pub const OWN_COMMANDS: [&str; 4] = ["session_view", "take_control", "session_keys", "let_go"];

/// Control ends by itself after this long without a key: while it lasts the
/// relay leaves the AI's questions to the person who has it.
const FORGOTTEN: Duration = Duration::from_secs(10 * 60);

/// A tab that calls no command for this long is taken to be closed: a tab in
/// sight looks at its session at least every ten seconds. A browser says
/// nothing when a tab closes, as the window did, so this is what ends the
/// commands that read and control the session, here and in the container.
const GONE: Duration = Duration::from_secs(60);

/// The key of a relay's session in [`Tabs`]. hivectl's names are the same in
/// capitals and small letters; a key cannot have the "." of a name, and a
/// name cannot have a ":".
fn key(relay: &str) -> String {
    relay.to_ascii_lowercase().replace('.', ":")
}

fn not_running(relay: &str) -> String {
    format!("{} is not running.", shown_name(relay))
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

/// The open session tabs: what each relay's session shows, and the cookie
/// token each relay's tab is known by.
#[derive(Default)]
pub struct Tabs {
    /// One watched session per relay, as the window had one window per
    /// relay.
    watched: Mutex<HashMap<String, Arc<Watched>>>,
    /// The cookie token of each relay's session tab.
    tokens: Mutex<HashMap<String, Arc<Watched>>>,
}

impl Tabs {
    /// The watched session of `relay`, making it if it is not there yet.
    pub fn watch_for(&self, relay: &str) -> Arc<Watched> {
        let mut watched = self.watched.lock().unwrap();
        watched
            .entry(key(relay))
            .or_insert_with(|| {
                Arc::new(Watched {
                    relay: relay.to_string(),
                    watch: Default::default(),
                    control: Default::default(),
                    seen: std::sync::Mutex::new(Instant::now()),
                    minded: Default::default(),
                    warned: Default::default(),
                })
            })
            .clone()
    }

    /// The token of the tab that shows `watched`'s session, minting one if
    /// no tab has it yet. One token per relay: a second tab on the same
    /// session is known by the same token, and the tokens cannot out number
    /// the relays.
    pub fn token_for(&self, watched: &Arc<Watched>) -> String {
        let mut tokens = self.tokens.lock().unwrap();
        if let Some((token, _)) = tokens
            .iter()
            .find(|(_, open)| Arc::ptr_eq(open, watched))
        {
            return token.clone();
        }
        let token = crate::secret::random_hex();
        tokens.insert(token.clone(), watched.clone());
        token
    }

    /// The watched session the cookie token `token` names, when it is one of
    /// this Forager's. What a session tab may reach rests on this lookup,
    /// not on anything the page says.
    pub fn by_token(&self, token: &str) -> Option<Arc<Watched>> {
        self.tokens.lock().unwrap().get(token).cloned()
    }
}

/// The relay a tab shows, and the command that reads its session while it
/// can be read. One snapshot at a time.
pub struct Watched {
    relay: String,
    watch: tokio::sync::Mutex<Option<Watch>>,
    control: tokio::sync::Mutex<Held>,
    /// When the tab last called a command.
    seen: std::sync::Mutex<Instant>,
    /// Whether [`Watched::end_when_gone`] waits for the tab to go.
    minded: std::sync::atomic::AtomicBool,
    /// Whether the run's one warning has been said: the tab asks for the
    /// session again and again, and a session that stays unreadable must not
    /// say why on every ask.
    warned: std::sync::atomic::AtomicBool,
}

/// Whether a tab has control of its session.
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
#[derive(Serialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
enum End {
    Forgotten,
    Lost,
}

impl Watched {
    /// End control once no key came for `after`. Waits for that as long as
    /// the tab has control, and keeps neither the tab nor its session.
    async fn end_when_forgotten(this: std::sync::Weak<Watched>, after: Duration) {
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

    /// The tab called a command now.
    fn seen(&self) {
        *self.seen.lock().unwrap() = Instant::now();
    }

    /// Wait for the tab to go, once a command reads or controls its session.
    /// Called with `watch` or `control` locked, so that it cannot miss the
    /// command [`Watched::end_when_gone`] would end.
    fn mind(this: &Arc<Watched>) {
        if !this.minded.swap(true, Ordering::SeqCst) {
            tokio::spawn(Watched::end_when_gone(Arc::downgrade(this), GONE));
        }
    }

    /// End the commands that read and control the session once the tab
    /// called nothing for `after`: it was closed, or is out of sight. A tab
    /// that comes back starts reading again; its control has ended, as when
    /// the session is lost.
    async fn end_when_gone(this: std::sync::Weak<Watched>, after: Duration) {
        loop {
            let Some(watched) = this.upgrade() else {
                return;
            };
            let until = *watched.seen.lock().unwrap() + after;
            if until <= Instant::now() {
                // The same order as `view`, which holds `watch` then takes
                // `control`.
                let mut watch = watched.watch.lock().await;
                let mut control = watched.control.lock().await;
                if *watched.seen.lock().unwrap() + after <= Instant::now() {
                    *watch = None;
                    if matches!(*control, Held::Yes(..)) {
                        *control = Held::Ended(End::Lost);
                    }
                    watched.minded.store(false, Ordering::SeqCst);
                    return;
                }
                continue;
            }
            drop(watched);
            tokio::time::sleep_until(until).await;
        }
    }

    /// Whether the tab has control, and why it ended if it did by itself.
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

/// What a session tab shows.
#[derive(Serialize)]
pub struct SessionView {
    relay: String,
    /// The container runtime, while the relay runs.
    isolation: Option<String>,
    state: Seen,
    snapshot: Option<Snapshot>,
    /// Whether this tab has control of the session.
    control: bool,
    /// Why its control ended by itself, until it is taken or given up again.
    ended: Option<End>,
}

#[derive(Serialize, Debug, PartialEq)]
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

/// Open a tab with the session of `relay`, or of the hive's own relay. As
/// the window opened a window, the answer says what the page does instead:
/// open the address of the new tab, which is on the origin of the session
/// tabs and leads to that one relay's session.
pub async fn open(relay: Option<String>, app: &Arc<App>) -> Result<Value, String> {
    let state = get_service_state().await?;
    let relay = relay
        .or_else(|| state.hive.as_ref().map(|hive| hive.hive_name.clone()))
        .ok_or("No hive is chosen.")?;
    validate_hive_name(&relay).map_err(|e| e.to_string())?;
    if running(&state, &relay).is_none() {
        return Err(not_running(&relay));
    }
    Ok(json!(Action::Open {
        url: app.session_tab_address(&relay),
        name: Some("session".into()),
    }))
}

/// Run the command `name` of a session tab on the session `watched` shows.
/// Which relay that is rests on the tab's cookie, not on the arguments.
pub async fn run(name: &str, args: Value, watched: &Arc<Watched>) -> Result<Value, String> {
    watched.seen();
    match name {
        "session_view" => Ok(json!(view(watched).await?)),
        "take_control" => take(watched).await,
        "session_keys" => {
            #[derive(Deserialize)]
            struct Keys {
                keys: String,
            }
            let keys = Keys::deserialize(args)
                .map_err(|e| format!("The argument keys is not right: {e}"))?;
            type_keys(watched, &keys.keys).await
        }
        "let_go" => {
            *watched.control.lock().await = Held::No;
            Ok(Value::Null)
        }
        _ => Err("This tab may not do that.".into()),
    }
}

/// Say why the session of `watched` cannot be read, once for a run of
/// failures: the tab asks for the session again and again, and the log is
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

/// What the session of `watched`'s relay shows now.
async fn view(watched: &Arc<Watched>) -> Result<SessionView, String> {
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
                    Err(e) => say_once(watched, &e.to_string()),
                }
            }
            if watch.is_some() {
                Watched::mind(watched);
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
                say_once(watched, why);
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

/// Take control of the session of `watched`'s relay.
async fn take(watched: &Arc<Watched>) -> Result<Value, String> {
    let mut control = watched.control.lock().await;
    if matches!(*control, Held::Yes(..)) {
        return Ok(Value::Null);
    }
    let state = get_service_state().await?;
    let relay = running(&state, &watched.relay).ok_or_else(|| not_running(&watched.relay))?;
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
    Watched::mind(watched);
    tokio::spawn(Watched::end_when_forgotten(
        Arc::downgrade(watched),
        FORGOTTEN,
    ));
    Ok(Value::Null)
}

/// Type `keys` in the session of `watched`'s relay, which the tab has taken
/// control of.
async fn type_keys(watched: &Arc<Watched>, keys: &str) -> Result<Value, String> {
    if keys.len() > MOST_KEYS {
        return Err("That is too much text at once.".into());
    }
    let mut control = watched.control.lock().await;
    let Held::Yes(line, last) = &mut *control else {
        return Err("This tab is not in control.".into());
    };
    if !line.keys(keys.as_bytes()).await {
        *control = Held::Ended(End::Lost);
        return Err("The session did not take the keys.".into());
    }
    *last = Instant::now();
    Ok(Value::Null)
}

#[cfg(test)]
#[path = "session_tests.rs"]
mod tests;
