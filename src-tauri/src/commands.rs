//! Tauri command handlers for the Forager window.

use crate::core::{
    state::{ForagerState, SetupChecks},
};
use crate::service::{get_service_state, send_command};
use crate::setup::run_setup_checks;
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_shell::ShellExt;

/// Run all first-run setup checks.
#[tauri::command]
pub async fn run_setup_checks_cmd() -> Result<SetupChecks, String> {
    Ok(run_setup_checks().await)
}

/// Initiate GitHub sign-in via device flow.
#[tauri::command]
pub async fn sign_in_github(app: AppHandle) -> Result<SignInResult, String> {
    let client_id = std::env::var("FORAGER_GITHUB_CLIENT_ID")
        .unwrap_or_else(|_| "Ov23liyourclientid".to_string());

    let device_url = format!("https://github.com/login/device?client_id={}", client_id);
    app.shell()
        .open(&device_url, None)
        .map_err(|e| format!("Failed to open browser: {}", e))?;

    Ok(SignInResult {
        success: true,
        error: None,
    })
}

/// Initiate Claude Code sign-in.
#[tauri::command]
pub async fn sign_in_claude_code(app: AppHandle) -> Result<SignInResult, String> {
    app.shell()
        .open("https://claude.ai/login", None)
        .map_err(|e| format!("Failed to open browser: {}", e))?;

    Ok(SignInResult {
        success: true,
        error: None,
    })
}

/// Open the permissions screen in a new window.
#[tauri::command]
pub async fn open_permissions(app: AppHandle) -> Result<(), String> {
    if let Some(window) = app.get_webview_window("permissions") {
        return window
            .set_focus()
            .map_err(|e| format!("Failed to focus permissions window: {}", e));
    }

    let _window = WebviewWindowBuilder::new(
        &app,
        "permissions",
        WebviewUrl::App("permissions.html".into()),
    )
    .title("Forager — Permissions")
    .inner_size(700.0, 600.0)
    .resizable(true)
    .build()
    .map_err(|e| format!("Failed to open permissions window: {}", e))?;

    Ok(())
}

/// Leave the first-run screen. Choosing a hive and giving consent is a later
/// screen; until it exists this goes to the main page.
#[tauri::command]
pub async fn proceed_to_consent(app: AppHandle) -> Result<(), String> {
    if let Some(window) = app.get_webview_window("main") {
        let url = window
            .url()
            .and_then(|url| url.join("index.html").map_err(tauri::Error::InvalidUrl))
            .map_err(|e| format!("Navigation failed: {}", e))?;
        window
            .navigate(url)
            .map_err(|e| format!("Navigation failed: {}", e))?;
    }
    Ok(())
}

/// Get current Forager state from the service.
#[tauri::command]
pub async fn get_state() -> Result<ForagerState, String> {
    let state = get_service_state().await;
    Ok(state)
}

/// Start contributing (join hive, start relay).
#[tauri::command]
pub async fn start_contributing() -> Result<(), String> {
    send_command(crate::service::ServiceCommand::Start).await
}

/// Pause the current task.
#[tauri::command]
pub async fn pause() -> Result<(), String> {
    send_command(crate::service::ServiceCommand::Pause).await
}

/// Resume from pause.
#[tauri::command]
pub async fn resume() -> Result<(), String> {
    send_command(crate::service::ServiceCommand::Resume).await
}

/// Set "no new tasks" mode.
#[tauri::command]
pub async fn set_no_new_tasks(enabled: bool) -> Result<(), String> {
    send_command(crate::service::ServiceCommand::SetNoNewTasks { enabled }).await
}

/// Quit with option to finish or hand back.
#[tauri::command]
pub async fn quit(finish_first: bool) -> Result<(), String> {
    send_command(crate::service::ServiceCommand::Quit { finish_first }).await
}

/// Update settings.
#[tauri::command]
pub async fn update_settings(
    quota_reserve_percent: Option<u8>,
    start_at_login: Option<bool>,
) -> Result<(), String> {
    send_command(crate::service::ServiceCommand::UpdateSettings {
        quota_reserve_percent,
        start_at_login,
    }).await
}

/// Join a hive by slug.
#[tauri::command]
pub async fn join_hive(hub: String, hive: String) -> Result<(), String> {
    send_command(crate::service::ServiceCommand::JoinHive { hub, hive }).await
}

/// Give consent for a hive/tool combination.
#[tauri::command]
pub async fn give_consent(hive: String, tool: String) -> Result<(), String> {
    send_command(crate::service::ServiceCommand::GiveConsent { hive, tool }).await
}

/// Show settings screen.
#[tauri::command]
pub async fn show_settings(app: AppHandle) -> Result<(), String> {
    let _window = WebviewWindowBuilder::new(
        &app,
        "settings",
        WebviewUrl::App("settings.html".into()),
    )
    .title("Forager — Settings")
    .inner_size(600.0, 500.0)
    .resizable(true)
    .build()
    .map_err(|e| format!("Failed to open settings window: {}", e))?;

    Ok(())
}

/// Close the permissions window.
#[tauri::command]
pub async fn close_permissions_window(app: AppHandle) -> Result<(), String> {
    if let Some(window) = app.get_webview_window("permissions") {
        window.close().map_err(|e| format!("Failed to close: {}", e))?;
    }
    Ok(())
}

#[derive(serde::Serialize)]
pub struct SignInResult {
    success: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}
