//! Tauri adapter for the background service.

pub use crate::core::service::{ensure_service_running, get_service_state, send_command};

use crate::core::{
    protocol::Event,
    service::{
        ForagerService,
        client::ServiceClient,
        notify,
        socket::{self, AlreadyRunning},
    },
};
use anyhow::Result;
use tracing::{info, warn};

/// Pass the running service's state to the window as it changes, as the
/// `forager://state` event and on the status surfaces (see `tray`).
/// Reconnects when the service restarts.
pub async fn watch_state(app_handle: tauri::AppHandle) {
    use tauri::Emitter;

    loop {
        match ServiceClient::connect(&socket::default_dir()).await {
            Ok(mut client) => {
                let _ = app_handle.emit("forager://state", client.state());
                crate::tray::show(&app_handle, client.state());
                loop {
                    match client.next_event().await {
                        Ok(Some(Event::State(state))) => {
                            let _ = app_handle.emit("forager://state", &state);
                            crate::tray::show(&app_handle, &state);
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
        tokio::time::sleep(tokio::time::Duration::from_secs(1)).await;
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
                if let Event::Notice { reason } = event {
                    let title = if notify::is_login_notice(&reason) {
                        "Forager needs you to sign in"
                    } else if notify::is_hand_back_notice(&reason) {
                        "Forager handed your paused task back"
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

        tokio::signal::ctrl_c().await?;
        info!("Shutdown signal received");

        service.shutdown().await?;
        Ok::<(), anyhow::Error>(())
    })?;

    // The service has no window and no tray, so returning from here would
    // hand the process to Tauri's event loop, which nothing ever ends: the
    // process would stay alive, doing nothing, until it is killed.
    info!("Forager background service stopped");
    std::process::exit(0);
}
