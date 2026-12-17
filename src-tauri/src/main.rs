//! Forager Tauri application entry point.

mod core;
mod setup;
mod service;
mod autostart;
mod commands;
mod tray;

use tauri::{Manager, RunEvent, WebviewWindowBuilder, webview::PageLoadEvent};

fn main() -> tauri::Result<()> {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .manage(commands::SignInState::default())
        .manage(tray::StatusSurfaces::default())
        .on_page_load(|webview, page| {
            if webview.label() == "main" && page.event() == PageLoadEvent::Started {
                // A reload or navigation abandons the previous page's device flow.
                webview.state::<commands::SignInState>().cancel_github(None);
            }
        })
        .setup(|app| {
            let args: Vec<String> = std::env::args().collect();
            if args.contains(&"--service".to_string()) {
                return service::run_service(app.handle().clone());
            }

            // The config marks the window `create: false` so that the
            // background service started above never opens one.
            for window in &app.config().app.windows {
                WebviewWindowBuilder::from_config(app.handle(), window)?.build()?;
            }

            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                if let Err(e) = service::ensure_service_running(&handle).await {
                    eprintln!("Failed to start service: {}", e);
                }
                tray::start(&handle).await;
                service::watch_state(handle).await;
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::run_setup_checks_cmd,
            commands::sign_in_github,
            commands::cancel_github_sign_in,
            commands::sign_in_claude_code,
            commands::submit_claude_code,
            commands::open_permissions,
            commands::proceed_to_consent,
            commands::get_state,
            commands::start_contributing,
            commands::pause,
            commands::resume,
            commands::set_no_new_tasks,
            commands::quit,
            commands::update_settings,
            commands::join_hive,
            commands::give_consent,
            commands::default_hub,
            commands::list_hub_hives,
            commands::open_hive_list,
            commands::joined_hives,
            commands::check_hive_rules,
            commands::consent_statement,
            commands::show_settings,
            commands::close_permissions_window,
        ])
        .build(tauri::generate_context!())?;

    app.run(|app, event| {
        // With a tray icon, closing the window leaves the icon showing the
        // state; "Hide status icon" in its menu ends this process.
        if let RunEvent::ExitRequested { code: None, api, .. } = event {
            if app.state::<tray::StatusSurfaces>().has_tray() {
                api.prevent_exit();
            }
        }
    });
    Ok(())
}
