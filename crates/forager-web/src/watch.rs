//! Pass the background service's state to every open tab as it changes, as
//! the window's `watch_state` does. Reconnects when the service restarts,
//! and starts it again, a few times, when it is gone. Returns once Forager
//! has quit.

use crate::server::App;
use forager_core::protocol::Event;
use forager_core::service::{client::ServiceClient, ensure_service_running, socket};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tracing::warn;

/// How many times in a row the service is started again before it is left
/// down until a page asks (`restart_service`).
const MAX_RESPAWNS: u32 = 5;

/// A connection that held this long starts the count again.
const HEALTHY_CONNECTION: Duration = Duration::from_secs(60);

pub async fn watch(app: Arc<App>) {
    let mut respawns = 0;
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
        if connected_at.is_some_and(|at: Instant| at.elapsed() >= HEALTHY_CONNECTION) {
            respawns = 0;
        }
        if respawns < MAX_RESPAWNS {
            respawns += 1;
            tokio::time::sleep(Duration::from_secs(1 << (respawns - 1))).await;
            if let Err(e) = ensure_service_running().await {
                warn!(
                    "Could not restart the background service ({respawns} of {MAX_RESPAWNS}): {e}"
                );
            }
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}
