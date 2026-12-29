//! The background service, run by this program with `--service`, as the
//! window runs it in `src-tauri/src/service/mod.rs`.
//!
//! The service is `forager-core`'s and needs no window. Its notices become
//! desktop notifications here, through the desktop's notification service on
//! the session bus, so they come whether a tab is open or not.

use forager_core::protocol::Event;
use forager_core::service::{ForagerService, notify, socket::AlreadyRunning};
use std::collections::HashMap;
use tracing::{info, warn};

/// The title of the notification for the service's notice `reason`, or None
/// when the notice is not one the contributor is told about on the desktop.
/// The same notices as the window's.
pub fn notification_title(reason: &str) -> Option<&'static str> {
    if notify::is_login_notice(reason) {
        Some("Forager needs you to sign in")
    } else if notify::is_hand_back_notice(reason) {
        Some("Forager handed your paused task back")
    } else if notify::is_known_bad_notice(reason) {
        Some("Forager has a known problem")
    } else {
        None
    }
}

/// Show a notification on the desktop.
async fn show(title: &str, body: &str) -> zbus::Result<()> {
    let connection = zbus::Connection::session().await?;
    let hints: HashMap<&str, zbus::Variant> = HashMap::new();
    connection
        .call_method(
            Some("org.freedesktop.Notifications"),
            "/org/freedesktop/Notifications",
            Some("org.freedesktop.Notifications"),
            "Notify",
            &(
                "Forager",
                0u32,
                "io.github.hivecommons.Forager",
                title,
                body,
                Vec::<&str>::new(),
                hints,
                -1i32,
            ),
        )
        .await?;
    Ok(())
}

/// Run the service until it is quit or signalled, then end the process.
pub fn run() -> anyhow::Result<()> {
    info!("Starting Forager background service");
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    rt.block_on(async {
        let service = match ForagerService::new().await {
            Ok(service) => service,
            Err(e) if e.is::<AlreadyRunning>() => {
                info!("A Forager service is already running; leaving it be");
                return Ok(());
            }
            Err(e) => return Err(e),
        };

        let mut events = service.subscribe();
        tokio::spawn(async move {
            while let Ok(event) = events.recv().await {
                if event == Event::Exiting {
                    break;
                }
                if let Event::Notice { reason } = event {
                    let Some(title) = notification_title(&reason) else { continue };
                    if let Err(e) = show(title, notify::notification_body(&reason)).await {
                        warn!("Cannot show the notification: {e}");
                    }
                }
            }
        });

        // SIGTERM is how a session manager ends the service at logout: it
        // takes the same path as Ctrl-C, so the relay is handed back.
        let mut sigterm =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
        tokio::select! {
            signal = tokio::signal::ctrl_c() => {
                signal?;
                info!("Shutdown signal received");
            }
            _ = sigterm.recv() => info!("Shutdown signal received"),
            _ = service.stopped() => info!("Forager was quit, or a newer one is taking over; stopping"),
        }
        service.shutdown_gracefully().await?;
        Ok::<(), anyhow::Error>(())
    })?;
    info!("Forager background service stopped");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notices_that_are_not_for_the_desktop_have_no_title() {
        assert_eq!(notification_title("something else happened"), None);
    }
}
