//! Status surfaces: a status notifier (tray) icon where the desktop offers
//! one, and otherwise the window title and a desktop notification when
//! Forager comes to need attention. What each surface shows comes from
//! `forager_core::status`; this module only puts it on screen.

use std::sync::Mutex;
use std::time::Duration;

use forager_core::ForagerState;
use forager_core::status::{self, StatusKind};
use tauri::image::Image;
use tauri::include_image;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{TrayIcon, TrayIconBuilder};
use tauri::{AppHandle, Manager, WebviewUrl, Wry};
use tauri_plugin_notification::NotificationExt;
use tracing::{info, warn};

/// The D-Bus name a desktop's tray host owns (the StatusNotifierItem
/// specification). GNOME without an AppIndicator extension has none.
const STATUS_NOTIFIER_WATCHER: &str = "org.kde.StatusNotifierWatcher";

/// `FORAGER_NO_TRAY=1` behaves as if the desktop had no tray; any other
/// value is ignored.
const NO_TRAY_ENV: &str = "FORAGER_NO_TRAY";

const MENU_STATUS: &str = "status";
const MENU_OPEN: &str = "open";
const MENU_RESTART: &str = "restart-service";
const MENU_QUIT: &str = "quit-forager";
const MENU_HIDE: &str = "hide-status-icon";

/// The Status page with its "Quit Forager?" dialog open.
const QUIT_PAGE: &str = "simple-view.html#quit";

/// The status surfaces of this window process, kept as app state.
#[derive(Default)]
pub struct StatusSurfaces(Mutex<Surfaces>);

#[derive(Default)]
struct Surfaces {
    /// Set once the desktop has been asked for a tray.
    started: bool,
    tray: Option<Tray>,
    /// The kind last shown, to change the tray icon only when it changes.
    last: Option<StatusKind>,
    /// The kind of the last state read from the service. A lost connection
    /// leaves it alone, so the no-tray notification sees the real
    /// transition across a disconnect rather than one from "Not connected".
    last_connected: Option<StatusKind>,
    /// The window title last shown, for a window opened again.
    title: Option<String>,
}

struct Tray {
    icon: TrayIcon<Wry>,
    /// The tray menu's first, read-only, item: what Forager is doing. Linux
    /// tray hosts do not show tooltips, so the state is also written here.
    summary: MenuItem<Wry>,
    /// The menu item that starts the background service again, enabled
    /// only while the service connection is lost.
    restart: MenuItem<Wry>,
}

impl StatusSurfaces {
    /// Whether a tray icon is showing. The app keeps running with its
    /// window closed only while there is one.
    pub fn has_tray(&self) -> bool {
        self.0.lock().is_ok_and(|surfaces| surfaces.tray.is_some())
    }
}

/// Ask the desktop for a tray icon, once. Without a status notifier host,
/// or when the icon cannot be made, the window title and notifications
/// carry the state instead.
pub async fn start(app: &AppHandle) {
    let surfaces = app.state::<StatusSurfaces>();
    if std::mem::replace(
        &mut surfaces.0.lock().expect("status surfaces").started,
        true,
    ) {
        return;
    }
    if !tray_available().await {
        return;
    }
    match build_tray(app) {
        Ok(tray) => surfaces.0.lock().expect("status surfaces").tray = Some(tray),
        Err(e) => warn!(
            "Could not make a tray icon, showing state in the window title instead: {}",
            e
        ),
    }
}

/// Show a state on every status surface.
pub fn show(app: &AppHandle, state: &ForagerState) {
    let (tray, previous) = put_on_surfaces(app, &status::surface(state));
    if tray.is_none() {
        if let Some(notice) = status::fallback_notice(previous, state) {
            if let Err(e) = app
                .notification()
                .builder()
                .title(notice.title)
                .body(notice.body)
                .show()
            {
                warn!("Could not show a notification: {}", e);
            }
        }
    }
}

/// Show that the service connection is lost, so no state is arriving to
/// show. Every surface says "Not connected" until one does again.
pub fn show_disconnected(app: &AppHandle) {
    put_on_surfaces(app, &status::disconnected());
}

/// Write a surface to the kept state, the window title and the tray.
/// Returns the tray's handles, and the kind of the last service state seen
/// before this call (`Disconnected` surfaces are not counted).
///
/// Take what is needed and let go of the lock before touching the
/// desktop: tray and window calls wait on the main thread, which itself
/// takes the lock when the tray menu reopens the window.
fn put_on_surfaces(
    app: &AppHandle,
    surface: &forager_core::status::StatusSurface,
) -> (Option<(TrayIcon<Wry>, MenuItem<Wry>, MenuItem<Wry>)>, Option<StatusKind>) {
    let (tray, previous, previous_connected) = {
        let surfaces = app.state::<StatusSurfaces>();
        let mut surfaces = surfaces.0.lock().expect("status surfaces");
        surfaces.title = Some(surface.title.clone());
        let tray = surfaces
            .tray
            .as_ref()
            .map(|tray| (tray.icon.clone(), tray.summary.clone(), tray.restart.clone()));
        let previous_connected = surfaces.last_connected;
        if surface.kind != StatusKind::Disconnected {
            surfaces.last_connected = Some(surface.kind);
        }
        (
            tray,
            surfaces.last.replace(surface.kind),
            previous_connected,
        )
    };

    // The title is set whether or not there is a tray: it costs nothing and
    // is what a window switcher or screen reader announces.
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.set_title(&surface.title);
    }

    if let Some((icon_handle, summary, restart)) = &tray {
        if previous != Some(surface.kind) {
            let _ = icon_handle.set_icon(Some(icon(surface.kind)));
        }
        // One line per named relay goes in the tooltip, where there is room;
        // the menu keeps its single summary line.
        let tooltip = if surface.relays.is_empty() {
            surface.summary.clone()
        } else {
            format!("{}\n{}", surface.summary, surface.relays.join("\n"))
        };
        let _ = icon_handle.set_tooltip(Some(&tooltip));
        let _ = summary.set_text(&surface.summary);
        // Restarting is the disconnected state's recovery action, so it is
        // the only state that offers it.
        let _ = restart.set_enabled(surface.kind == StatusKind::Disconnected);
    }
    (tray, previous_connected)
}

/// Whether the desktop has a status notifier host for a tray icon: hidden
/// with `FORAGER_NO_TRAY=1`, and absent when no host answers. Says why in
/// the log either way, so a missing icon never has to be guessed at.
async fn tray_available() -> bool {
    if no_tray_requested() {
        info!("{}=1: showing state in the window title and notifications", NO_TRAY_ENV);
        return false;
    }
    match tokio::time::timeout(Duration::from_secs(2), status_notifier_present()).await {
        Ok(Ok(present)) => {
            if !present {
                info!(
                    "No status notifier on this desktop; showing state in the window title and notifications"
                );
            }
            present
        }
        Ok(Err(e)) => {
            warn!("Could not ask the session bus for a tray: {}", e);
            false
        }
        Err(_) => {
            warn!("The session bus did not say whether there is a tray");
            false
        }
    }
}

/// Whether `FORAGER_NO_TRAY` asks for the tray icon to be hidden: only `=1`
/// does, as `docs/using-forager.md` documents. `0`, empty and unset leave
/// the tray on; any other value is ignored with a warning, so an operator
/// who missets the variable learns why the icon is still there instead of
/// guessing.
fn no_tray_requested() -> bool {
    no_tray_from(std::env::var_os(NO_TRAY_ENV))
}

fn no_tray_from(value: Option<std::ffi::OsString>) -> bool {
    match value {
        Some(value) if value == "1" => true,
        Some(value) if value.is_empty() || value == "0" => false,
        Some(value) => {
            warn!(
                "Ignoring {}={:?}: only {}=1 hides the tray icon",
                NO_TRAY_ENV,
                value,
                NO_TRAY_ENV
            );
            false
        }
        None => false,
    }
}

async fn status_notifier_present() -> anyhow::Result<bool> {
    let connection = zbus::Connection::session().await?;
    let bus = zbus::fdo::DBusProxy::new(&connection).await?;
    let name = zbus::names::BusName::try_from(STATUS_NOTIFIER_WATCHER)?;
    Ok(bus.name_has_owner(name).await?)
}

/// The tray icon for a kind: Forager's own icon, with a badge in the lower
/// left corner that has its own shape as well as its own colour, so the five
/// can be told apart without colour vision. Idle has none. The SVG beside each
/// picture is what it was made from.
fn icon(kind: StatusKind) -> Image<'static> {
    match kind {
        StatusKind::Working => include_image!("icons/tray/working.png"),
        StatusKind::Paused => include_image!("icons/tray/paused.png"),
        StatusKind::Idle => include_image!("icons/tray/idle.png"),
        StatusKind::NeedsAttention => include_image!("icons/tray/needs-attention.png"),
        StatusKind::Disconnected => include_image!("icons/tray/disconnected.png"),
    }
}

/// The tray menu from top to bottom: each item's id, its words, and whether
/// it can be chosen when the icon appears.
fn menu_items() -> [(&'static str, &'static str, bool); 5] {
    [
        (MENU_STATUS, "Forager", false),
        (MENU_OPEN, "Open Forager", true),
        // The disconnected state's recovery action; enabled only then (see
        // `put_on_surfaces`).
        (MENU_RESTART, "Restart service", false),
        // Closes this window process only; the background service, and any
        // task, keep running.
        (MENU_HIDE, "Hide status icon", true),
        // Ends everything, after asking in the window.
        (MENU_QUIT, "Quit Forager", true),
    ]
}

fn build_tray(app: &AppHandle) -> tauri::Result<Tray> {
    let [summary, open, restart, hide, quit] = menu_items()
        .map(|(id, text, enabled)| MenuItem::with_id(app, id, text, enabled, None::<&str>));
    let (summary, restart) = (summary?, restart?);
    let menu = Menu::with_items(app, &[&summary, &open?, &restart, &hide?, &quit?])?;
    let icon = TrayIconBuilder::with_id("forager-status")
        .icon(icon(StatusKind::Idle))
        .tooltip("Forager")
        .menu(&menu)
        .on_menu_event(|app, event| {
            if event.id() == MENU_OPEN {
                open_window(app);
            } else if event.id() == MENU_RESTART {
                let app = app.clone();
                tauri::async_runtime::spawn(async move {
                    if let Err(e) = crate::service::restart_service().await {
                        warn!("Could not restart the background service: {}", e);
                    }
                });
            } else if event.id() == MENU_QUIT {
                ask_to_quit(app);
            } else if event.id() == MENU_HIDE {
                app.exit(0);
            }
        })
        .build(app)?;
    Ok(Tray { icon, summary, restart })
}

/// Show the main window, making it again if it was closed. Public for the
/// single-instance plugin: a second launch lands here, in the first
/// process, instead of adding a second tray icon.
pub fn open_window(app: &AppHandle) {
    open_window_at(app, None);
}

/// Ask in the window whether to quit Forager: only there is room to choose
/// what happens to a running task, and to say why a quit was refused.
fn ask_to_quit(app: &AppHandle) {
    open_window_at(app, Some(QUIT_PAGE));
}

/// Show the main window, at `page` when one is given.
fn open_window_at(app: &AppHandle, page: Option<&str>) {
    if crate::service::leaving() {
        return;
    }
    if let Some(window) = app.get_webview_window("main") {
        if let Some(page) = page {
            let shown = window
                .url()
                .and_then(|url| url.join(page).map_err(tauri::Error::InvalidUrl))
                .and_then(|url| window.navigate(url));
            if let Err(e) = shown {
                warn!("Could not show {} in the Forager window: {}", page, e);
            }
        }
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
        return;
    }
    let Some(config) = app.config().app.windows.iter().find(|w| w.label == "main") else {
        return;
    };
    let mut config = config.clone();
    if let Some(page) = page {
        config.url = WebviewUrl::App(page.into());
    }
    match crate::commands::main_window(app, &config).and_then(|builder| builder.build()) {
        Ok(window) => {
            let title = app
                .try_state::<StatusSurfaces>()
                .and_then(|surfaces| surfaces.0.lock().ok().and_then(|s| s.title.clone()));
            if let Some(title) = title {
                let _ = window.set_title(&title);
            }
            let _ = window.set_focus();
        }
        Err(e) => warn!("Could not open the Forager window: {}", e),
    }
}

#[cfg(test)]
#[path = "tray_icon_tests.rs"]
mod icon_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tray_menu_can_quit_forager() {
        let usable: Vec<&str> = menu_items()
            .into_iter()
            .filter(|(_, _, enabled)| *enabled)
            .map(|(_, text, _)| text)
            .collect();
        assert_eq!(usable, ["Open Forager", "Hide status icon", "Quit Forager"]);
    }

    #[test]
    fn only_one_hides_the_tray() {
        assert!(!no_tray_from(None));
        assert!(!no_tray_from(Some(std::ffi::OsString::new())));
        assert!(!no_tray_from(Some("0".into())));
        assert!(no_tray_from(Some("1".into())));
        assert!(!no_tray_from(Some("yes".into())));
    }
}
