//! Pass the background service's state to every open tab as it changes.
//! Reconnects when the service restarts, and starts it again, a few times,
//! when it is gone. Returns once Forager has quit.

use crate::server::App;
use forager_core::protocol::Event;
use forager_core::service::{client::ServiceClient, ensure_service_running, socket};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tracing::warn;

/// How many times in a row the service is started again before it is left
/// down until a page asks (`restart_service`).
const MAX_RESPAWNS: u32 = 5;

/// A connection that held this long starts the count again.
const HEALTHY_CONNECTION: Duration = Duration::from_secs(60);

/// Consecutive starts of the service since the last connection that held,
/// whether they were this loop's own or a contributor's restart ask.
static RESPAWNS: AtomicU32 = AtomicU32::new(0);

/// Set once the contributor has quit Forager and this process is ending.
/// The service ended by a signal — the quit the service refused — goes
/// without the `Exiting` event the graceful quit sends, so without this the
/// lost connection would read as a crash and the service would come back,
/// contributing again after the contributor ended it. The window's `LEAVING`
/// guard keeps exactly that from happening.
static LEAVING: AtomicBool = AtomicBool::new(false);

/// Whether this process is ending because the contributor quit Forager.
pub fn leaving() -> bool {
    LEAVING.load(Ordering::Relaxed)
}

/// End this Forager: nothing starts the service again after it. Set before
/// the service is ended by a signal, which takes as long as its relays do.
pub fn leave() {
    LEAVING.store(true, Ordering::Relaxed);
}

/// Take [`leave`] back, so a test can watch a quit from its start. Only for
/// the tests, which hold [`TEST_TURN`] while they do.
#[cfg(test)]
pub(crate) fn stay() {
    LEAVING.store(false, Ordering::Relaxed);
}

/// Runs the tests that change whether Forager is quitting one at a time:
/// this crate's tests run in parallel, and each needs the quit state to
/// itself for the turns it takes. The tests that give an environment variable
/// a value of their own (`crate::test_env`) take turns here too.
#[cfg(test)]
pub(crate) static TEST_TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Start the service again, as the `restart_service` command asks: the
/// count of consecutive starts begins again, so this loop keeps trying
/// after that attempt too. Nothing is started once Forager is quitting.
pub async fn restart_service() -> Result<(), String> {
    RESPAWNS.store(0, Ordering::Relaxed);
    ensure_service().await
}

/// Start the service unless it runs, as a page's command asks: nothing is
/// started once Forager is quitting, as the window's
/// `ensure_service_running` refuses to.
pub async fn ensure_service() -> Result<(), String> {
    if leaving() {
        return Err("Forager is quitting.".into());
    }
    ensure_service_running().await.map_err(|e| e.to_string())
}

pub async fn watch(app: Arc<App>) {
    loop {
        let mut connected_at = None;
        match ServiceClient::connect(&socket::default_dir()).await {
            Ok(mut client) => {
                connected_at = Some(Instant::now());
                app.publish("forager://state", json!(client.state()));
                loop {
                    match client.next_event().await {
                        Ok(Some(Event::State(state))) => {
                            app.publish("forager://state", json!(state))
                        }
                        Ok(Some(Event::Exiting)) => {
                            app.publish("forager://exited", Value::Null);
                            return;
                        }
                        Ok(Some(_)) => {}
                        Ok(None) => break,
                        Err(e) => {
                            warn!("Lost the service connection: {e}");
                            break;
                        }
                    }
                }
            }
            Err(e) => warn!("Cannot connect to the service: {e}"),
        }
        app.publish("forager://disconnected", Value::Null);
        if leaving() {
            // The service was ended by a signal, which says nothing on its
            // way out: tell the tabs here, and end with it, as the window's
            // `leave` does (`crate::server` sees this loop go).
            app.publish("forager://exited", Value::Null);
            return;
        }
        if connected_at.is_some_and(|at: Instant| at.elapsed() >= HEALTHY_CONNECTION) {
            RESPAWNS.store(0, Ordering::Relaxed);
        }
        let attempt = RESPAWNS.load(Ordering::Relaxed);
        if attempt < MAX_RESPAWNS {
            RESPAWNS.store(attempt + 1, Ordering::Relaxed);
            tokio::time::sleep(Duration::from_secs(1 << attempt)).await;
            // The quit the service refused can land while that waits.
            if !leaving() {
                if let Err(e) = ensure_service_running().await {
                    warn!(
                        "Could not restart the background service ({} of {MAX_RESPAWNS}): {e}",
                        attempt + 1
                    );
                }
            }
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

#[cfg(test)]
#[path = "watch_tests.rs"]
mod tests;
