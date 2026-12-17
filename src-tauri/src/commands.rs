//! Tauri command handlers for the Forager window.

use crate::core::{
    hive::JoinedHive,
    join::{self, HubHive, ModelChoice, RulesCheck},
    protocol::Command,
    state::ForagerState,
};
use crate::service::{get_service_state, send_command};
use crate::setup::{self, SetupView};
use forager_core::{
    hive::{
        hivectl::{auth, HivectlClient},
        http, Hive,
    },
    signin::github,
};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Mutex,
};
use tauri::{ipc::Channel, AppHandle, Manager, State, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_opener::OpenerExt;
use tokio::sync::oneshot;

/// The configured hivectl path, resolved in one place for every command.
/// `None` means `hivectl` on `PATH`; no setting names another path yet.
fn hivectl_path() -> Option<String> {
    None
}

type CodeReply = oneshot::Sender<Option<String>>;

#[derive(Default)]
pub struct SignInState {
    active: tokio::sync::Mutex<()>,
    github_saved: AtomicBool,
    claude_prompt: Mutex<Option<(u32, CodeReply)>>,
}

#[derive(Clone, serde::Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum SignInEvent {
    DeviceCode { code: String },
    NeedCode { prompt_id: u32 },
}

/// Run all first-run setup checks.
#[tauri::command]
pub async fn run_setup_checks_cmd(signin: State<'_, SignInState>) -> Result<SetupView, String> {
    let github_saved = signin.github_saved.load(Ordering::Acquire);
    Ok(setup::run_setup_checks_with(hivectl_path().as_deref(), github_saved).await)
}

#[tauri::command]
pub async fn sign_in_github(
    app: AppHandle,
    signin: State<'_, SignInState>,
    progress: Channel<SignInEvent>,
) -> Result<(), String> {
    let _active = signin
        .active
        .try_lock()
        .map_err(|_| "A sign-in is already in progress.")?;
    if setup::github_signed_in(signin.github_saved.load(Ordering::Acquire)).await {
        return Ok(());
    }
    let client_id = setup::github_client_id().ok_or(setup::GITHUB_FALLBACK)?;
    if !auth::AuthCapabilities::detect_with(hivectl_path().as_deref())
        .await
        .supports("github.sign_in_stdin")
    {
        return Err(setup::GITHUB_FALLBACK.into());
    }

    let token = github::authorize(&client_id, |code| {
        progress
            .send(SignInEvent::DeviceCode { code: code.into() })
            .map_err(|_| "Could not display the GitHub sign-in code.")?;
        open_browser(&app, github::VERIFICATION_URL)
    })
    .await?;

    tokio::task::spawn_blocking(move || {
        HivectlClient::new(hivectl_path())
            .and_then(|client| client.github_sign_in(&token))
            .map_err(|_| "hivectl could not save the GitHub sign-in.")
    })
    .await
    .map_err(|_| "hivectl could not save the GitHub sign-in.")??;
    signin.github_saved.store(true, Ordering::Release);
    Ok(())
}

#[tauri::command]
pub async fn sign_in_claude_code(
    app: AppHandle,
    signin: State<'_, SignInState>,
    progress: Channel<SignInEvent>,
) -> Result<(), String> {
    let _active = signin
        .active
        .try_lock()
        .map_err(|_| "A sign-in is already in progress.")?;
    if !auth::AuthCapabilities::detect_with(hivectl_path().as_deref())
        .await
        .supports("ai_login.claude")
    {
        return Err(setup::CLAUDE_FALLBACK.into());
    }

    let result = auth::sign_in_claude_with(
        hivectl_path().as_deref(),
        |url| open_browser(&app, url),
        || async {
            let (send, receive) = oneshot::channel();
            let prompt_id = progress.id();
            *signin.claude_prompt.lock().unwrap() = Some((prompt_id, send));
            progress.send(SignInEvent::NeedCode { prompt_id }).ok()?;
            receive.await.ok().flatten()
        },
    )
    .await;
    signin.claude_prompt.lock().unwrap().take();
    result.map_err(str::to_owned)
}

#[tauri::command]
pub fn submit_claude_code(
    signin: State<'_, SignInState>,
    prompt_id: u32,
    code: Option<String>,
) -> Result<(), &'static str> {
    let expired = "The Claude Code prompt expired. Start sign-in again.";
    let mut prompt = signin.claude_prompt.lock().unwrap();
    if !prompt.as_ref().is_some_and(|(id, _)| *id == prompt_id) {
        return Err(expired);
    }
    let (_, sender) = prompt.take().ok_or(expired)?;
    sender.send(code).map_err(|_| expired)
}

fn open_browser(app: &AppHandle, url: &str) -> Result<(), &'static str> {
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|_| "Could not open the browser for sign-in.")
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

/// Leave the first-run screen for choosing a hive and giving consent.
#[tauri::command]
pub async fn proceed_to_consent(app: AppHandle) -> Result<(), String> {
    if let Some(window) = app.get_webview_window("main") {
        let url = window
            .url()
            .and_then(|url| url.join("choose-hive.html").map_err(tauri::Error::InvalidUrl))
            .map_err(|e| format!("Navigation failed: {}", e))?;
        window
            .navigate(url)
            .map_err(|e| format!("Navigation failed: {}", e))?;
    }
    Ok(())
}

/// Get current Forager state from the running service.
#[tauri::command]
pub async fn get_state() -> Result<ForagerState, String> {
    get_service_state().await
}

/// Start contributing to the joined hive.
#[tauri::command]
pub async fn start_contributing() -> Result<ForagerState, String> {
    send_command(Command::Start).await
}

/// Pause the current task.
#[tauri::command]
pub async fn pause() -> Result<ForagerState, String> {
    send_command(Command::Pause).await
}

/// Resume from pause.
#[tauri::command]
pub async fn resume() -> Result<ForagerState, String> {
    send_command(Command::Resume).await
}

/// Set "no new tasks" mode.
#[tauri::command]
pub async fn set_no_new_tasks(enabled: bool) -> Result<ForagerState, String> {
    send_command(if enabled {
        Command::NoNewTasks
    } else {
        Command::AllowNewTasks
    })
    .await
}

/// Quit with option to finish or hand back.
#[tauri::command]
pub async fn quit(finish_first: bool) -> Result<ForagerState, String> {
    send_command(Command::Quit { finish_first }).await
}

/// Update settings. Only the quota reserve belongs to the service;
/// `start_at_login` is not handled here yet, as before.
#[tauri::command]
pub async fn update_settings(
    quota_reserve_percent: Option<u8>,
    start_at_login: Option<bool>,
) -> Result<ForagerState, String> {
    let _ = start_at_login;
    match quota_reserve_percent {
        Some(percent) => send_command(Command::SetReserve { percent }).await,
        None => get_service_state().await,
    }
}

/// Join a hive by slug.
#[tauri::command]
pub async fn join_hive(hub: String, hive: String) -> Result<ForagerState, String> {
    send_command(Command::JoinHive { hub, hive }).await
}

/// Give consent for a hive/tool combination.
#[tauri::command]
pub async fn give_consent(hive: String, tool: String) -> Result<ForagerState, String> {
    send_command(Command::GiveConsent { hive, tool }).await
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

/// The hub Forager lists hives from unless `FORAGER_HUB_URL` names another.
const DEFAULT_HUB: &str = "https://hive.hivecommons.dev";

/// Run a hivectl call off the async runtime: hivectl is a separate process.
async fn with_hivectl<T, F>(call: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce(&HivectlClient) -> Result<T, crate::core::hive::HiveError> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(move || {
        let client = HivectlClient::new(hivectl_path()).map_err(|e| e.to_string())?;
        call(&client).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The hub to list hives from.
#[tauri::command]
pub async fn default_hub() -> Result<String, String> {
    Ok(std::env::var("FORAGER_HUB_URL").unwrap_or_else(|_| DEFAULT_HUB.to_string()))
}

/// The hub's hives with description and open work, each marked joined when
/// hivectl already has it. A hive the hub gives no description for gets its
/// owner's, or else its repository's, when either can be read.
#[tauri::command]
pub async fn list_hub_hives(hub: String) -> Result<Vec<HubHive>, String> {
    with_hivectl(move |client| {
        let mut hives = join::hub_hives(client, &hub)?;
        http::fill_descriptions(hives.iter_mut().map(|hive| &mut hive.listing));
        Ok(hives)
    })
    .await
}

/// Open the hub's hive list in the browser, where a contributor asks a
/// hive for access. Forager cannot ask itself: the request needs a
/// browser session on the hub.
#[tauri::command]
pub async fn open_hive_list(app: AppHandle, hub: String) -> Result<(), String> {
    let base = http::http_base(&hub).map_err(|e| e.to_string())?;
    app.opener()
        .open_url(format!("{base}/#hives"), None::<&str>)
        .map_err(|_| "Could not open the browser.".to_string())
}

/// The hives joined so far, read from hivectl each time.
#[tauri::command]
pub async fn joined_hives() -> Result<Vec<JoinedHive>, String> {
    with_hivectl(|client| crate::core::hive::Hive::joined_hives(client)).await
}

/// The hive's accepted models and minimum effort, set against the
/// contributor's choice.
#[tauri::command]
pub async fn check_hive_rules(hive: String, model: String, effort: String) -> Result<RulesCheck, String> {
    let choice = ModelChoice {
        tool: join::DEFAULT_TOOL.to_string(),
        model,
        effort,
    };
    with_hivectl(move |client| join::check_hive_rules(client, &hive, &choice)).await
}

/// The consent statement and the words of its confirmation.
#[tauri::command]
pub async fn consent_statement() -> Result<ConsentStatement, String> {
    Ok(ConsentStatement {
        points: join::CONSENT_STATEMENT.iter().map(|p| p.to_string()).collect(),
        confirmation: join::CONSENT_CONFIRMATION.to_string(),
        tool: join::DEFAULT_TOOL.to_string(),
    })
}

#[derive(serde::Serialize)]
pub struct ConsentStatement {
    points: Vec<String>,
    confirmation: String,
    tool: String,
}
