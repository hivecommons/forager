//! Tauri adapter for the background service.

pub use crate::core::service::{get_service_state, replace_other_build, send_command};

use crate::core::{
    protocol::Event,
    service::{
        self as core_service, ForagerService,
        client::ServiceClient,
        notify,
        socket::{self, AlreadyRunning},
    },
};
use anyhow::Result;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};
use tracing::{info, warn};

/// Consecutive respawns of the background service since the last
/// connection that held, whether they were `watch_state`'s own or a
/// contributor's restart ask. Bounded by [`MAX_RESPAWNS`] so a service
/// that dies as fast as it starts does not respawn forever.
static RESPAWNS: AtomicU32 = AtomicU32::new(0);

/// How many times the window process starts the service again on its own
/// before it leaves the service down (and reconnecting) until a
/// contributor asks.
const MAX_RESPAWNS: u32 = 5;

/// A connection that held this long shows the service was healthy, so the
/// next crash starts the respawn budget from scratch. A shorter one only
/// says the service died as fast as it started, which the budget bounds.
const HEALTHY_CONNECTION: Duration = Duration::from_secs(60);

/// The wait before respawn attempt `n` (1-based): one second, doubling,
/// so repeated crashes back off.
fn respawn_delay(attempt: u32) -> Duration {
    Duration::from_secs(1u64 << attempt.saturating_sub(1).min(6))
}

/// Set once the contributor has quit Forager and this process is ending.
static LEAVING: AtomicBool = AtomicBool::new(false);

/// Whether this process is ending because the contributor quit Forager.
pub fn leaving() -> bool {
    LEAVING.load(Ordering::Relaxed)
}

/// Start the background service unless it runs. Every start in this process
/// comes through here, so that none brings back a service that was quit.
pub async fn ensure_service_running() -> Result<()> {
    if leaving() {
        anyhow::bail!("Forager is quitting");
    }
    core_service::ensure_service_running().await
}

/// End this process, once: hide its windows, wait until the service has let
/// go of its socket, then exit, which closes the windows and removes the
/// tray icon.
pub async fn leave(app: &tauri::AppHandle) {
    use tauri::Manager;

    if LEAVING.swap(true, Ordering::Relaxed) {
        return;
    }
    info!("Forager was quit; closing the window");
    for window in app.webview_windows().values() {
        let _ = window.hide();
    }
    if !core_service::wait_for_service_end().await {
        warn!("The background service has not let go of its socket; closing the window anyway");
    }
    app.exit(0);
}

/// Start the background service again: the recovery action the tray and
/// the window offer while disconnected. Resets the respawn budget, so
/// `watch_state` keeps trying after this attempt too.
pub async fn restart_service() -> Result<()> {
    RESPAWNS.store(0, Ordering::Relaxed);
    ensure_service_running().await
}

/// Pass the running service's state to the window as it changes, as the
/// `forager://state` event and on the status surfaces (see `tray`).
/// Reconnects when the service restarts, and restarts the service itself
/// when it is gone: nothing else in the window process does.
pub async fn watch_state(app_handle: tauri::AppHandle) {
    use tauri::Emitter;

    let mut connected_at: Option<Instant> = None;
    loop {
        match ServiceClient::connect(&socket::default_dir()).await {
            Ok(mut client) => {
                connected_at = Some(Instant::now());
                let _ = app_handle.emit("forager://state", client.state());
                crate::tray::show(&app_handle, client.state());
                loop {
                    match client.next_event().await {
                        Ok(Some(Event::State(state))) => {
                            let _ = app_handle.emit("forager://state", &state);
                            crate::tray::show(&app_handle, &state);
                        }
                        Ok(Some(Event::Exiting)) => {
                            leave(&app_handle).await;
                            return;
                        }
                        Ok(Some(_)) => {}
                        Ok(None) => break,
                        Err(e) => {
                            warn!("Lost the service connection: {}", e);
                            break;
                        }
                    }
                }
                // The connection is lost: without this, the tray would
                // keep the last state's icon while no state arrives, and the
                // window its last state, the running time still counting.
                let _ = app_handle.emit("forager://disconnected", ());
                crate::tray::show_disconnected(&app_handle);
            }
            Err(e) => {
                warn!("Cannot connect to the service: {}", e);
                let _ = app_handle.emit("forager://disconnected", ());
                crate::tray::show_disconnected(&app_handle);
            }
        }
        if connected_at.is_some_and(|at| at.elapsed() >= HEALTHY_CONNECTION) {
            RESPAWNS.store(0, Ordering::Relaxed);
        }
        connected_at = None;
        // The service is gone and nothing respawns it but this loop, whose
        // reconnecting alone would only retry the socket forever. Start it
        // again, bounded, before the next connection attempt; a service
        // someone else restarted is left alone by `ensure_service_running`.
        let attempt = RESPAWNS.load(Ordering::Relaxed);
        if attempt < MAX_RESPAWNS {
            RESPAWNS.store(attempt + 1, Ordering::Relaxed);
            tokio::time::sleep(respawn_delay(attempt + 1)).await;
            if let Err(e) = ensure_service_running().await {
                warn!(
                    "Could not restart the background service (attempt {} of {}): {}",
                    attempt + 1,
                    MAX_RESPAWNS,
                    e
                );
            }
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

/// Run the service in --service mode (background process).
pub fn run_service(app_handle: tauri::AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    // The subscriber was installed by `main` (`logging`): the window
    // process spawns this one with stderr on /dev/null, so the shared
    // rolling file is the only sink either process can be read from.
    info!("Starting Forager background service");

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;

    rt.block_on(async {
        let service = match ForagerService::new().await {
            Ok(service) => service,
            Err(e) if e.is::<AlreadyRunning>() => {
                info!("A Forager service is already running; leaving it be");
                std::process::exit(0);
            }
            Err(e) => return Err(e),
        };

        let mut events = service.subscribe();
        tokio::spawn(async move {
            use tauri_plugin_notification::NotificationExt;
            while let Ok(event) = events.recv().await {
                // The last event. The service ends once nobody listens.
                if event == Event::Exiting {
                    break;
                }
                if let Event::Notice { reason } = event {
                    let title = if notify::is_login_notice(&reason) {
                        "Forager needs you to sign in"
                    } else if notify::is_hand_back_notice(&reason) {
                        "Forager handed your paused task back"
                    } else if notify::is_known_bad_notice(&reason) {
                        "Forager has a known problem"
                    } else {
                        continue;
                    };
                    let shown = app_handle
                        .notification()
                        .builder()
                        .title(title)
                        .body(notify::notification_body(&reason))
                        .show();
                    if let Err(e) = shown {
                        warn!("Cannot show the notification: {}", e);
                    }
                }
            }
        });

        // SIGTERM is how a session manager ends the service at logout (and
        // how `kill` does), so it takes the same path as Ctrl-C: without
        // this, the service dies without handing its relay back or
        // stopping it, and the relay keeps running unsupervised.
        let mut sigterm =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
        tokio::select! {
            signal = tokio::signal::ctrl_c() => {
                signal?;
                info!("Shutdown signal received");
            }
            _ = sigterm.recv() => {
                info!("Shutdown signal received");
            }
            _ = service.stopped() => {
                info!("Forager was quit, or a newer window is taking over; stopping");
            }
        }

        service.shutdown_gracefully().await?;
        Ok::<(), anyhow::Error>(())
    })?;

    // The service has no window and no tray, so returning from here would
    // hand the process to Tauri's event loop, which nothing ever ends: the
    // process would stay alive, doing nothing, until it is killed.
    info!("Forager background service stopped");
    std::process::exit(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn no_service_is_started_after_forager_was_quit() {
        LEAVING.store(true, Ordering::Relaxed);
        let error = ensure_service_running().await.unwrap_err();
        assert_eq!(error.to_string(), "Forager is quitting");
        let error = restart_service().await.unwrap_err();
        assert_eq!(error.to_string(), "Forager is quitting");
    }

    #[test]
    fn respawn_delay_doubles_from_one_second() {
        assert_eq!(respawn_delay(1), Duration::from_secs(1));
        assert_eq!(respawn_delay(2), Duration::from_secs(2));
        assert_eq!(respawn_delay(3), Duration::from_secs(4));
        assert_eq!(respawn_delay(4), Duration::from_secs(8));
        assert_eq!(respawn_delay(5), Duration::from_secs(16));
    }

    #[test]
    fn respawn_delay_is_capped_for_any_attempt() {
        assert_eq!(respawn_delay(7), Duration::from_secs(64));
        assert_eq!(respawn_delay(u32::MAX), Duration::from_secs(64));
    }
}
