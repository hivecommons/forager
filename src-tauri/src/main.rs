//! Forager Tauri application entry point.

mod core;
mod setup;
mod service;
mod autostart;
mod commands;
mod feedback;
mod logging;
mod session;
mod tray;

use tauri::{Manager, RunEvent, webview::PageLoadEvent};
use tracing::warn;

fn main() -> tauri::Result<()> {
    // Before anything else, so both this window process and the
    // `--service` process it spawns log somewhere a desktop launch can
    // read: without a subscriber every warn! below was a no-op.
    logging::init();

    // The background service is this same executable, started again with
    // `--service` by the window process. It must not take part in
    // single-instance detection: the window process that spawned it
    // already holds the name, and the plugin exits any process that finds
    // the name taken.
    let service_mode = std::env::args().any(|arg| arg == "--service");

    let mut builder = tauri::Builder::default();
    if !service_mode {
        // Registered first, as the plugin asks: a second launch ends in
        // this callback, in the first process, rather than leaving a
        // second process with a second tray icon behind the first.
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            tray::open_window(app);
        }));
    }
    let app = builder
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .manage(commands::SignInState::default())
        .manage(tray::StatusSurfaces::default())
        .manage(session::Sessions::default())
        .manage(feedback::Kept::default())
        .on_page_load(|webview, page| {
            if webview.label() == "main" && page.event() == PageLoadEvent::Started {
                // A reload or navigation abandons the previous page's sign-in.
                webview.state::<commands::SignInState>().page_left();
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
                commands::main_window(app.handle(), window)?.build()?;
            }

            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                if let Err(e) = service::replace_other_build().await {
                    warn!("Cannot replace the service of another build: {}", e);
                }
                if let Err(e) = service::ensure_service_running().await {
                    warn!("Failed to start service: {}", e);
                }
                tray::start(&handle).await;
                service::watch_state(handle).await;
            });

            Ok(())
        })
        .invoke_handler(session::kept_apart(tauri::generate_handler![
            commands::run_setup_checks_cmd,
            commands::install_hivectl,
            commands::sign_in_github,
            commands::cancel_github_sign_in,
            commands::sign_in_claude_code,
            commands::submit_claude_code,
            commands::open_permissions,
            commands::open_help,
            commands::open_on_github,
            commands::proceed_to_consent,
            commands::get_state,
            commands::restart_service,
            commands::start_contributing,
            commands::pause,
            commands::resume,
            commands::set_no_new_tasks,
            commands::quit,
            commands::keep_contributing,
            commands::dismiss_relay,
            commands::dismiss_not_started_again,
            commands::quit_forager,
            commands::update_settings,
            commands::set_relay_role,
            commands::set_relay_model,
            commands::set_default_model,
            commands::tool_models,
            commands::set_tool,
            commands::set_limits,
            commands::computer,
            commands::set_task_limit,
            commands::set_tool_key,
            commands::remove_tool_key,
            commands::set_tool_address,
            commands::add_relay,
            commands::edit_relay,
            commands::remove_relay,
            commands::join_hive,
            commands::give_consent,
            commands::default_hub,
            commands::list_hub_hives,
            commands::find_hive,
            commands::accept_http,
            commands::describe_hives,
            commands::open_hive_list,
            commands::joined_hives,
            commands::finished_tasks,
            commands::build_commit,
            commands::check_hive_rules,
            commands::offered_models,
            commands::consent_statement,
            commands::show_settings,
            commands::close_permissions_window,
            session::open_session,
            session::session_view,
            session::take_control,
            session::session_keys,
            session::let_go,
            feedback::kept_feedback,
            feedback::keep_feedback,
            feedback::open_issues,
            feedback::feedback_account,
            feedback::feedback_report,
            feedback::send_feedback,
            feedback::look_for_feedback,
            feedback::finish_in_browser,
        ]))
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
