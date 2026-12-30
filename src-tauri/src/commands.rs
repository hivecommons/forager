//! Tauri command handlers for the Forager window.

use crate::core::{
    hive::JoinedHive,
    join::{self, FoundHive, HubHive, ModelChoice, ModelOffer, RulesCheck},
    protocol::Command,
    settings::hivectl_path,
    state::ForagerState,
    tools::models_for,
};
use crate::service::{ensure_service_running, get_service_state, leave, send_command};
use crate::setup::{self, SetupView};
use forager_core::{
    hive::{
        activity::{self, Activity},
        descriptions,
        hivectl::{auth, download, HivectlClient},
        http, Hive,
    },
    service::{
        client::{refusal_code, send_command_after},
        socket::default_dir,
    },
    signin::github,
};
use std::sync::Mutex;
use tauri::utils::config::WindowConfig;
use tauri::{ipc::Channel, AppHandle, Manager, State, WebviewUrl, WebviewWindowBuilder, Wry};
use tauri_plugin_opener::OpenerExt;
use tokio::sync::oneshot;

type CodeReply = oneshot::Sender<Option<String>>;

#[derive(Default)]
pub struct SignInState {
    active: tokio::sync::Mutex<()>,
    github_cancel: Mutex<Option<(u32, oneshot::Sender<()>)>>,
    checking: tokio::sync::Mutex<()>,
    claude_prompt: Mutex<Option<(u32, CodeReply)>>,
}

impl SignInState {
    /// Returns false if cancelled before the credential handoff.
    async fn github_sign_in(
        &self,
        attempt_id: u32,
        authorize: impl std::future::Future<Output = Result<Option<String>, String>>,
        save: impl AsyncFnOnce(String) -> Result<(), String>,
    ) -> Result<bool, String> {
        let _active = self
            .active
            .try_lock()
            .map_err(|_| "A sign-in is already in progress.")?;
        let (cancel, cancelled) = oneshot::channel();
        *self.github_cancel.lock().unwrap() = Some((attempt_id, cancel));
        let authorization = tokio::select! {
            _ = cancelled => return Ok(false),
            result = authorize => result,
        };
        // Retire cancellation before writing credentials. A cancel that took
        // the sender while authorization finished still wins.
        if self.github_cancel.lock().unwrap().take().is_none() {
            return Ok(false);
        }
        if let Some(token) = authorization? {
            save(token).await?;
        }
        Ok(true)
    }

    /// The page that began a sign-in is gone, and with it what it showed: nobody
    /// can finish that sign-in.
    pub(crate) fn page_left(&self) {
        self.cancel_github(None);
        // Dropping the sender ends the wait for Claude Code's code.
        self.claude_prompt.lock().unwrap().take();
    }

    pub(crate) fn cancel_github(&self, attempt_id: Option<u32>) {
        let mut pending = self.github_cancel.lock().unwrap();
        if pending
            .as_ref()
            .is_some_and(|(id, _)| attempt_id.is_none_or(|attempt| attempt == *id))
        {
            // Dropping the sender wakes the authorization task.
            pending.take();
        }
    }
}

#[cfg(test)]
#[path = "sign_in_tests.rs"]
mod sign_in_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn github_cancellation_releases_the_shared_sign_in_lock() {
        let sign_in = SignInState::default();
        let (started, waiting) = oneshot::channel();
        let first = sign_in.github_sign_in(
            1,
            async {
                started.send(()).unwrap();
                std::future::pending().await
            },
            async |_| panic!("a cancelled sign-in must never save credentials"),
        );
        let cancel = async {
            waiting.await.unwrap();
            assert!(sign_in.active.try_lock().is_err());
            sign_in.cancel_github(Some(1));
        };

        let (result, ()) = tokio::time::timeout(std::time::Duration::from_secs(1), async {
            tokio::join!(first, cancel)
        })
        .await
        .expect("GitHub sign-in should stop polling after cancellation");
        assert!(!result.unwrap());
        assert!(sign_in.active.try_lock().is_ok());
        assert!(
            sign_in
                .github_sign_in(2, async { Ok(Some("fixture".into())) }, async |token| {
                    assert_eq!(token, "fixture");
                    Ok(())
                })
                .await
                .unwrap()
        );
    }

    #[test]
    fn the_window_ends_only_when_the_service_does() {
        use forager_core::service::state_machine::ServiceStateMachine;
        use forager_core::state::AfterTask;

        let ended = ServiceStateMachine::initial_state();
        let mut waiting = ended.clone();
        waiting.after_task = Some(AfterTask::Quit);
        let refused = Err("The relay could not be stopped (RELAY_STOP_FAILED)".to_string());
        let starting = Err("Try again in a moment. (START_IN_PROGRESS)".to_string());

        assert_eq!(exit_step(&Ok(ended.clone()), false), ExitStep::Leave);
        assert_eq!(exit_step(&Ok(ended), true), ExitStep::Leave);
        assert_eq!(exit_step(&Ok(waiting), false), ExitStep::Stay);
        assert_eq!(exit_step(&refused, false), ExitStep::Stay);
        assert_eq!(exit_step(&refused, true), ExitStep::EndService);
        assert_eq!(exit_step(&starting, true), ExitStep::Stay);
    }

    #[test]
    fn welcome_leads_to_the_statement_until_it_is_agreed_to() {
        use forager_core::service::state_machine::ServiceStateMachine;

        let mut state = ServiceStateMachine::initial_state();
        assert_eq!(
            after_welcome(&Ok(state.clone())),
            "consent.html?from=welcome"
        );
        state.setup.consent = forager_core::state::CheckResult::Ok;
        assert_eq!(after_welcome(&Ok(state)), "choose-hive.html");
        // The Hives page says that the service does not answer.
        assert_eq!(
            after_welcome(&Err("no answer".to_string())),
            "choose-hive.html"
        );
    }

    #[test]
    fn help_window_opens_the_built_help_pages() {
        for page in ["getting-started", "troubleshooting", "permissions", "what-you-agreed-to"] {
            assert_eq!(help_path(page, None), Ok(format!("help/{page}.html")));
        }
        assert_eq!(
            help_path("getting-started", Some("3-choosing-a-hive")),
            Ok("help/getting-started.html#3-choosing-a-hive".to_string())
        );
        assert_eq!(
            help_path("troubleshooting", Some("relay_stopped--the-relay-stopped")),
            Ok("help/troubleshooting.html#relay_stopped--the-relay-stopped".to_string())
        );
    }

    #[test]
    fn help_window_refuses_a_page_that_is_not_a_help_page() {
        for page in [
            "",
            "first-run",
            "getting-started.html",
            "../first-run",
            "help/getting-started",
            "/getting-started",
            "https://example.com/getting-started",
            "Getting-Started",
            "getting-started#after-you-start",
            "getting-started?x",
            " getting-started",
        ] {
            assert_eq!(
                help_path(page, Some("after-you-start")),
                Err(format!("There is no help page named {page:?}."))
            );
        }
    }

    #[test]
    fn help_window_refuses_a_section_that_is_not_a_heading_id() {
        for section in [
            "",
            "../first-run.html",
            "a/b",
            "a#b",
            "a?b",
            "a b",
            "a%2Fb",
            "a.b",
            "a:b",
            "A-Section",
            "https://example.com",
            "caf\u{e9}",
            "a\nb",
        ] {
            assert_eq!(
                help_path("getting-started", Some(section)),
                Err(format!("{section:?} is not a section of a help page."))
            );
        }
    }

    #[test]
    fn help_window_keeps_help_pages_and_sends_web_links_to_the_browser() {
        let link = |address: &str| help_link(&tauri::Url::parse(address).unwrap());
        for address in [
            "tauri://localhost/help/getting-started.html",
            "tauri://localhost/help/getting-started.html#after-you-start",
            "tauri://localhost/help/troubleshooting.html#diagnostics",
        ] {
            assert_eq!(link(address), HelpLink::Show, "{address}");
        }
        for address in [
            "https://github.com/hivecommons/forager/blob/main/docs/using-forager.md#logs",
            "https://example.com/",
        ] {
            assert_eq!(link(address), HelpLink::Browser, "{address}");
        }
        for address in [
            "tauri://localhost/",
            "tauri://localhost/first-run.html",
            "tauri://localhost/help/",
            "tauri://localhost/help/first-run.html",
            "tauri://localhost/help/../first-run.html",
            "tauri://localhost/helpful.html",
            "tauri://example.com/help/getting-started.html",
            "http://example.com/",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "data:text/html,hello",
            "mailto:someone@example.com",
        ] {
            assert_eq!(link(address), HelpLink::Refuse, "{address}");
        }
    }

    #[test]
    fn main_window_keeps_the_app_and_sends_web_links_to_the_browser() {
        let link = |address: &str| app_link(&tauri::Url::parse(address).unwrap());
        for address in [
            "tauri://localhost/first-run.html",
            "tauri://localhost/help.html#after-you-start",
            "tauri://localhost/help-troubleshooting.html",
        ] {
            assert_eq!(link(address), HelpLink::Show, "{address}");
        }
        for address in [
            "https://github.com/hivecommons/forager/issues/new/choose",
            "https://github.com/hivecommons/forager/blob/main/docs/using-forager.md#logs",
        ] {
            assert_eq!(link(address), HelpLink::Browser, "{address}");
        }
        for address in [
            "tauri://example.com/first-run.html",
            "http://example.com/",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "data:text/html,hello",
        ] {
            assert_eq!(link(address), HelpLink::Refuse, "{address}");
        }
    }

    #[test]
    fn only_an_issue_of_a_github_repository_has_an_address_to_open() {
        for (repository, number, address) in [
            ("owner/repo", "7", "https://github.com/owner/repo/issues/7"),
            (
                "My-Org_1/.github",
                "27042",
                "https://github.com/My-Org_1/.github/issues/27042",
            ),
        ] {
            assert_eq!(issue_address(repository, number).as_deref(), Ok(address));
        }
        for repository in [
            "",
            "owner",
            "owner/",
            "/repo",
            "owner/repo/extra",
            "owner/..",
            "../repo",
            "gitlab.com/repo",
            "https://gitlab.com/owner/repo",
            "owner@example.com/repo",
            "owner/repo?x",
            "owner/repo#x",
            "owner/repo\\x",
            "owner/repo\n",
            "owner/r\u{e9}po",
        ] {
            assert!(issue_address(repository, "7").is_err(), "{repository:?}");
        }
        for number in ["", "#7", "-7", "7a", " 7", "7/../8", "7?x", "\u{0667}"] {
            assert!(issue_address("owner/repo", number).is_err(), "{number:?}");
        }
    }
}

#[derive(Clone, serde::Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum SignInEvent {
    GithubStarted { attempt_id: u32 },
    GithubSaving,
    DeviceCode { code: String },
    NeedCode { prompt_id: u32 },
}

/// Run all first-run setup checks.
#[tauri::command]
pub async fn run_setup_checks_cmd(signin: State<'_, SignInState>) -> Result<SetupView, String> {
    let _checking = signin.checking.lock().await;
    let view = setup::run_setup_checks_with(hivectl_path().as_deref()).await;
    ensure_service_running().await.map_err(|e| e.to_string())?;
    send_command(Command::UpdateSetup {
        checks: view.checks.clone(),
    })
    .await?;
    Ok(view)
}

/// Download, verify and install hivectl, as the checks offered to.
#[tauri::command]
pub async fn install_hivectl(signin: State<'_, SignInState>) -> Result<(), String> {
    let _checking = signin.checking.lock().await;
    download::install().await
}

#[tauri::command]
pub async fn sign_in_github(
    app: AppHandle,
    signin: State<'_, SignInState>,
    progress: Channel<SignInEvent>,
) -> Result<bool, String> {
    let attempt_id = progress.id();
    signin
        .github_sign_in(
            attempt_id,
            async {
                progress
                    .send(SignInEvent::GithubStarted { attempt_id })
                    .map_err(|e| format!("Could not start GitHub sign-in in this window: {e}"))?;
                let client_id = setup::github_client_id();
                if !auth::AuthCapabilities::detect_with(hivectl_path().as_deref())
                    .await
                    .supports("github.sign_in_stdin")
                {
                    return Err(setup::GITHUB_FALLBACK.into());
                }

                let token = github::authorize(&client_id, |code| {
                    progress
                        .send(SignInEvent::DeviceCode { code: code.into() })
                        .map_err(|e| {
                            // forager-core's callback takes a fixed
                            // `&'static str` error, so the wording stays;
                            // the cause is only logged.
                            tracing::warn!("Could not display the GitHub sign-in code: {e}");
                            "Could not display the GitHub sign-in code."
                        })?;
                    open_browser(&app, github::VERIFICATION_URL)
                })
                .await?;
                Ok(Some(token))
            },
            async |token| {
                let _ = progress.send(SignInEvent::GithubSaving);
                tokio::task::spawn_blocking(move || {
                    HivectlClient::new(hivectl_path())
                        .and_then(|client| client.github_sign_in(&token))
                        .map_err(|e| format!("hivectl could not save the GitHub sign-in: {e}"))
                })
                .await
                .map_err(|e| format!("hivectl could not save the GitHub sign-in: {e}"))??;
                Ok(())
            },
        )
        .await
}

#[tauri::command]
pub fn cancel_github_sign_in(signin: State<'_, SignInState>, attempt_id: u32) {
    signin.cancel_github(Some(attempt_id));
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
    result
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
    app.opener().open_url(url, None::<&str>).map_err(|e| {
        // The sign-in callbacks in forager-core take a fixed `&'static str`
        // error, so the wording stays; the cause is only logged, for the
        // window process's log sink.
        tracing::warn!("Could not open the browser for sign-in: {e}");
        "Could not open the browser for sign-in."
    })
}

/// The address on GitHub of the issue or pull request `number` of
/// `repository`. GitHub leads on from it when the number is a pull request's.
/// Both come from a hive, so anything but `owner/name` and digits is refused:
/// a page can never use this to open another site. `taskOnGitHub` in
/// `ui/simple-view-model.ts` has the same rule.
fn issue_address(repository: &str, number: &str) -> Result<String, String> {
    let owner_has_dot = repository
        .split('/')
        .next()
        .is_some_and(|owner| owner.contains('.'));
    if owner_has_dot || !descriptions::is_repository_name(repository) {
        return Err(format!("{repository:?} is not a repository on GitHub."));
    }
    if number.is_empty() || !number.chars().all(|c| c.is_ascii_digit()) {
        return Err(format!("{number:?} is not the number of an issue."));
    }
    Ok(format!("https://github.com/{repository}/issues/{number}"))
}

/// Open an issue or pull request on GitHub in the browser.
#[tauri::command]
pub async fn open_on_github(
    app: AppHandle,
    repository: String,
    number: String,
) -> Result<(), String> {
    let address = issue_address(&repository, &number)?;
    app.opener()
        .open_url(address, None::<&str>)
        .map_err(|e| format!("Could not open the browser: {e}"))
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

/// The help pages `scripts/build-help.mjs` builds from `docs/`.
const HELP_PAGES: [&str; 4] = ["getting-started", "troubleshooting", "permissions", "what-you-agreed-to"];

/// Where a help page is inside the app: `help/<page>.html`, with
/// `#<section>` after it when a section is asked for. `page` must be one of
/// [`HELP_PAGES`], and `section` may hold only the characters the heading
/// ids of those pages are made of, so that a page can never use this to
/// open another file or another site.
fn help_path(page: &str, section: Option<&str>) -> Result<String, String> {
    if !HELP_PAGES.contains(&page) {
        return Err(format!("There is no help page named {page:?}."));
    }
    let Some(section) = section else {
        return Ok(format!("help/{page}.html"));
    };
    let in_an_id = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_';
    if section.is_empty() || !section.chars().all(in_an_id) {
        return Err(format!("{section:?} is not a section of a help page."));
    }
    Ok(format!("help/{page}.html#{section}"))
}

/// What a window does with an address it is asked to show.
#[derive(Debug, PartialEq)]
enum HelpLink {
    /// A page of the app that belongs in the window: show it there.
    Show,
    /// A page on the web: open it in the browser instead.
    Browser,
    /// Anything else: do nothing.
    Refuse,
}

/// Decide what the Help window does with `url`. On Linux the app's own
/// pages are at `tauri://localhost/`, and the help pages are the files
/// `help/<page>.html` there.
fn help_link(url: &tauri::Url) -> HelpLink {
    if url.scheme() == "tauri" && url.host_str() == Some("localhost") {
        let page = url
            .path()
            .strip_prefix("/help/")
            .and_then(|file| file.strip_suffix(".html"));
        if page.is_some_and(|page| HELP_PAGES.contains(&page)) {
            HelpLink::Show
        } else {
            HelpLink::Refuse
        }
    } else if url.scheme() == "https" {
        HelpLink::Browser
    } else {
        HelpLink::Refuse
    }
}

/// Decide what the main window does with `url`: it shows the app's own pages,
/// and nothing from anywhere else, which would take the app's place.
fn app_link(url: &tauri::Url) -> HelpLink {
    match (url.scheme(), url.host_str()) {
        ("tauri", Some("localhost")) => HelpLink::Show,
        ("https", _) => HelpLink::Browser,
        _ => HelpLink::Refuse,
    }
}

/// Do as `link` says with `url`, and say whether the window shows it.
fn follow(app: &AppHandle, url: &tauri::Url, link: HelpLink) -> bool {
    if link == HelpLink::Browser {
        if let Err(e) = app.opener().open_url(url.as_str(), None::<&str>) {
            tracing::warn!("Could not open a link in the browser: {e}");
        }
    }
    link == HelpLink::Show
}

/// The main window, from its entry in `tauri.conf.json`. A link that leads
/// to the web, as the Help page has, opens in the browser.
pub fn main_window<'a>(
    app: &'a AppHandle,
    config: &WindowConfig,
) -> tauri::Result<WebviewWindowBuilder<'a, Wry, AppHandle>> {
    let browser = app.clone();
    Ok(WebviewWindowBuilder::from_config(app, config)?
        .on_navigation(move |url| follow(&browser, url, app_link(url))))
}

/// Open the Help window at a help page, and at one section of it when
/// `section` is given. There is one Help window: asking again moves it to
/// the new place and brings it to the front. A link on a help page that
/// leads to the web opens in the browser.
#[tauri::command]
pub async fn open_help(
    app: AppHandle,
    page: String,
    section: Option<String>,
) -> Result<(), String> {
    let path = help_path(&page, section.as_deref())?;

    if let Some(window) = app.get_webview_window("help") {
        let url = window
            .url()
            .and_then(|url| url.join(&format!("/{path}")).map_err(tauri::Error::InvalidUrl))
            .map_err(|e| format!("Failed to open help: {}", e))?;
        window
            .navigate(url)
            .map_err(|e| format!("Failed to open help: {}", e))?;
        let _ = window.unminimize();
        let _ = window.show();
        return window
            .set_focus()
            .map_err(|e| format!("Failed to focus help window: {}", e));
    }

    let browser = app.clone();
    let _window = WebviewWindowBuilder::new(&app, "help", WebviewUrl::App(path.into()))
        .title("Forager — Help")
        .inner_size(760.0, 640.0)
        .resizable(true)
        .on_navigation(move |url| follow(&browser, url, help_link(url)))
        .build()
        .map_err(|e| format!("Failed to open help window: {}", e))?;

    Ok(())
}

/// The page after Welcome: the consent statement, until it is agreed to.
fn after_welcome(state: &Result<ForagerState, String>) -> &'static str {
    match state {
        Ok(state) if state.setup.consent != forager_core::state::CheckResult::Ok => {
            "consent.html?from=welcome"
        }
        _ => "choose-hive.html",
    }
}

/// Leave the first-run screen for giving consent, once, and choosing a hive.
#[tauri::command]
pub async fn proceed_to_consent(app: AppHandle) -> Result<(), String> {
    let next = after_welcome(&get_service_state().await);
    if let Some(window) = app.get_webview_window("main") {
        let url = window
            .url()
            .and_then(|url| url.join(next).map_err(tauri::Error::InvalidUrl))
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

/// Start the background service again: the recovery action the window
/// offers while disconnected from it.
#[tauri::command]
pub async fn restart_service() -> Result<(), String> {
    crate::service::restart_service().await.map_err(|e| e.to_string())
}

/// Start contributing to the joined hive. `relay` names a named relay to
/// start instead of the hive's own. `resume` starts the relays again that ran
/// until a restart.
#[tauri::command]
pub async fn start_contributing(
    signin: State<'_, SignInState>,
    relay: Option<String>,
    resume: Option<bool>,
) -> Result<ForagerState, String> {
    let checks = async { run_setup_checks_cmd(signin).await.map(|_| ()) };
    let resume = resume.unwrap_or(false);
    let start = if resume { Command::ResumeLending } else { Command::Start { relay } };
    send_command_after(&default_dir(), checks, start).await
}

/// Pause the current task, on the named relay when one is given.
#[tauri::command]
pub async fn pause(relay: Option<String>) -> Result<ForagerState, String> {
    send_command(Command::Pause { relay }).await
}

/// Resume from pause, on the named relay when one is given.
#[tauri::command]
pub async fn resume(relay: Option<String>) -> Result<ForagerState, String> {
    send_command(Command::Resume { relay }).await
}

/// Set "no new tasks" mode, on the named relay when one is given.
#[tauri::command]
pub async fn set_no_new_tasks(
    enabled: bool,
    relay: Option<String>,
) -> Result<ForagerState, String> {
    send_command(if enabled {
        Command::NoNewTasks { relay }
    } else {
        Command::AllowNewTasks { relay }
    })
    .await
}

/// Quit with option to finish or hand back. `relay` names one relay to stop
/// alone, keeping the service — and every other relay — running.
#[tauri::command]
pub async fn quit(finish_first: bool, relay: Option<String>) -> Result<ForagerState, String> {
    send_command(Command::Quit { finish_first, relay }).await
}

/// Quit Forager: the service stops every relay and ends, and then this
/// process ends too, with its windows and tray icon. With `finish_first` that
/// waits for the running task, and the state returned says so. A refusal
/// leaves everything running, unless the contributor quits `anyway`: then a
/// service that cannot take the command is ended by a signal.
#[tauri::command]
pub async fn quit_forager(
    app: AppHandle,
    finish_first: bool,
    anyway: bool,
) -> Result<ForagerState, String> {
    let answer = send_command(Command::Exit {
        finish_first,
        anyway,
    })
    .await;
    match exit_step(&answer, anyway) {
        ExitStep::Stay => {}
        ExitStep::Leave => leave(&app).await,
        ExitStep::EndService => {
            if let Err(e) = forager_core::service::end_service().await {
                tracing::warn!("Quitting without the background service: {e}");
            }
            leave(&app).await;
        }
    }
    answer.map_err(|e| {
        if refusal_code(&e) == Some("parse_error") {
            "The background service is from an older Forager and cannot quit by itself.".into()
        } else {
            e
        }
    })
}

/// What this process does after the service answered an `Exit`.
#[derive(Debug, PartialEq)]
enum ExitStep {
    /// Nothing: a task is finished first, or the exit was refused.
    Stay,
    /// The service is ending; this process ends too.
    Leave,
    /// The service did not take the exit; end it with a signal, then leave.
    EndService,
}

fn exit_step(answer: &Result<ForagerState, String>, anyway: bool) -> ExitStep {
    match answer {
        Ok(state) if state.after_task.is_some() => ExitStep::Stay,
        Ok(_) => ExitStep::Leave,
        // The relay about to start would outlive the service.
        Err(e) if refusal_code(e) == Some("START_IN_PROGRESS") => ExitStep::Stay,
        Err(_) if anyway => ExitStep::EndService,
        Err(_) => ExitStep::Stay,
    }
}

/// Take a named relay that ended by itself off the list of all relays.
#[tauri::command]
pub async fn dismiss_relay(relay: String) -> Result<ForagerState, String> {
    send_command(Command::Dismiss { relay }).await
}

/// Offer the relays that ran until a restart no more.
#[tauri::command]
pub async fn dismiss_not_started_again() -> Result<ForagerState, String> {
    send_command(Command::DismissNotStartedAgain).await
}

/// Take back a quit that waits for its task, so that every relay takes tasks
/// again, or only `relay`.
#[tauri::command]
pub async fn keep_contributing(relay: Option<String>) -> Result<ForagerState, String> {
    send_command(Command::KeepContributing { relay }).await
}

/// Save a second, named relay for the joined hive, with its own role, model,
/// effort and AI tool.
#[tauri::command]
pub async fn add_relay(
    name: String,
    role: Option<String>,
    model: String,
    effort: String,
    tool: Option<String>,
) -> Result<ForagerState, String> {
    send_command(Command::AddRelay {
        name,
        role,
        model,
        effort,
        tool,
    })
    .await
}

/// Save the role, model, effort and limits of a relay, for its next start.
#[tauri::command]
pub async fn edit_relay(
    name: String,
    role: Option<String>,
    model: String,
    effort: String,
    limits: forager_core::settings::RelayLimits,
    copies: Option<u32>,
) -> Result<ForagerState, String> {
    send_command(Command::EditRelay {
        name,
        role,
        model,
        effort,
        limits,
        copies,
    })
    .await
}

/// Remove the relay saved as `name`, stopping it first if Forager runs it.
#[tauri::command]
pub async fn remove_relay(name: String) -> Result<ForagerState, String> {
    send_command(Command::RemoveRelay { name }).await
}

/// Update the settings the service saves: the quota reserve, and whether
/// Forager starts at login. The service is the only writer of the settings
/// file, so both go to it over the socket.
#[tauri::command]
pub async fn update_settings(
    quota_reserve_percent: Option<u8>,
    start_at_login: Option<bool>,
) -> Result<ForagerState, String> {
    send_command(Command::UpdateSettings { quota_reserve_percent, start_at_login, skin: None }).await
}

/// Set the agent role a relay asks its hive for the next time it starts.
/// `relay` names the relay the role is for; without one it is the joined
/// hive's own. An empty role, or none, goes back to general work.
#[tauri::command]
pub async fn set_relay_role(
    role: Option<String>,
    relay: Option<String>,
) -> Result<ForagerState, String> {
    send_command(Command::SetRole { role, relay }).await
}

/// Save the model and effort the relay of `hive` is given the next time it
/// starts. `hive` must be the joined hive. An empty model or effort is not
/// chosen: the default then applies.
#[tauri::command]
pub async fn set_relay_model(
    hive: String,
    model: String,
    effort: String,
) -> Result<ForagerState, String> {
    send_command(Command::SetModel { hive, model, effort }).await
}

/// Save the model and effort, for the chosen AI tool, of every hive that has
/// none of its own. An empty one is not chosen.
#[tauri::command]
pub async fn set_default_model(model: String, effort: String) -> Result<ForagerState, String> {
    send_command(Command::SetDefaultModel { model, effort }).await
}

/// The models Forager offers for `tool`, whatever a hive accepts.
#[tauri::command]
pub fn tool_models(tool: String) -> Vec<&'static str> {
    models_for(&tool).to_vec()
}

/// Choose the AI tool Forager lends to `hive`, which must be the joined hive,
/// one of `forager_core::tools::TOOLS`, or an empty one for the default; without
/// a `hive`, the default. Refused when that would change the joined hive's
/// tool while any relay runs.
#[tauri::command]
pub async fn set_tool(hive: Option<String>, tool: String) -> Result<ForagerState, String> {
    send_command(Command::SetTool { hive, tool }).await
}

/// Set the limits of the relays of `hive`, which must be the joined hive, from
/// their next start; without a `hive`, of every hive without its own.
#[tauri::command]
pub async fn set_limits(
    hive: Option<String>,
    limits: forager_core::settings::RelayLimits,
) -> Result<ForagerState, String> {
    send_command(Command::SetLimits { hive, limits }).await
}

/// The memory and processors of this computer.
#[tauri::command]
pub fn computer() -> forager_core::computer::Computer {
    forager_core::computer::read()
}

/// Choose after how many new tasks a relay of `tool` ends, 0 for no limit, for
/// a tool whose usage hive cannot read. A running relay keeps its own limit.
#[tauri::command]
pub async fn set_task_limit(tool: String, limit: u32) -> Result<ForagerState, String> {
    send_command(Command::SetTaskLimit { tool, limit }).await
}

/// Keep an API key for an AI tool in the desktop's password store. `name` is
/// the variable the tool reads it from, and `address` the one of the server the
/// key was entered for, empty for none.
#[tauri::command]
pub async fn set_tool_key(
    tool: String,
    name: String,
    key: forager_core::keys::Secret,
    address: String,
) -> Result<ForagerState, String> {
    let address = Some(address);
    send_command(Command::SetToolKey { tool, name, key, address }).await
}

/// Forget the API key kept for an AI tool.
#[tauri::command]
pub async fn remove_tool_key(tool: String, name: String) -> Result<ForagerState, String> {
    send_command(Command::RemoveToolKey { tool, name }).await
}

/// Save the address of the contributor's own server for an AI tool, or forget
/// it when it is empty.
#[tauri::command]
pub async fn set_tool_address(tool: String, address: String) -> Result<ForagerState, String> {
    send_command(Command::SetToolAddress { tool, address }).await
}

/// Join a hive by slug. `hub` is the hub the hive was listed on and
/// `address` is the hive's own address.
#[tauri::command]
pub async fn join_hive(
    hub: String,
    address: Option<String>,
    hive: String,
) -> Result<ForagerState, String> {
    send_command(Command::JoinHive { hub, address, hive }).await
}

/// Accept that the connection to `hive` at `address` is not encrypted, which
/// joining and starting it wait for.
#[tauri::command]
pub async fn accept_http(hive: String, address: String) -> Result<ForagerState, String> {
    send_command(Command::AcceptHttp { hive, address }).await
}

/// Agree to the consent statement with the number `statement`.
#[tauri::command]
pub async fn give_consent(statement: u32) -> Result<ForagerState, String> {
    send_command(Command::GiveConsent { statement }).await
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
/// hivectl already has it. A hive the hub gives no description for has the one
/// kept from an earlier `describe_hives`, if any.
#[tauri::command]
pub async fn list_hub_hives(hub: String) -> Result<Vec<HubHive>, String> {
    with_hivectl(move |client| {
        let mut hives = join::hub_hives(client, &hub)?;
        descriptions::fill_descriptions(hives.iter_mut().map(|hive| &mut hive.listing));
        Ok(hives)
    })
    .await
}

/// The hive that answers at `address`, for a hive that is not on a hub. It is
/// asked without a login, and nothing is registered.
#[tauri::command]
pub async fn find_hive(address: String) -> Result<FoundHive, String> {
    let accepted = get_service_state().await?.http_accepted;
    with_hivectl(move |client| join::find_hive(client, &address, &accepted)).await
}

/// A description `describe_hives` found, for the hive at `index` of its list.
#[derive(Clone, serde::Serialize)]
pub struct FoundDescription {
    index: usize,
    description: String,
}

/// Look up the descriptions the hub did not give for `hives`, a list from
/// `list_hub_hives`: the owner's, or else the repository's, when either can
/// be read. Each is sent to `found` as soon as it is there.
#[tauri::command]
pub async fn describe_hives(
    hives: Vec<HubHive>,
    found: Channel<FoundDescription>,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let listings: Vec<_> = hives.into_iter().map(|hive| hive.listing).collect();
        descriptions::look_up_descriptions(&listings, move |index, description| {
            let _ = found.send(FoundDescription { index, description });
        });
    })
    .await
    .map_err(|e| e.to_string())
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

/// The commit the running app was built from, or `null` when that is not known.
#[tauri::command]
pub fn build_commit() -> Option<crate::core::version::BuildCommit> {
    crate::core::version::build_commit()
}

/// The contributor's tasks that ended on the chosen hive in the last `days`
/// days, or why they cannot be shown.
#[tauri::command]
pub async fn finished_tasks(days: u16) -> Result<Activity, String> {
    let state = get_service_state().await?;
    Ok(activity::activity(state.hive.as_ref(), state.http_unaccepted, days).await)
}

/// The hive's accepted models and minimum effort, set against the
/// contributor's choice.
#[tauri::command]
pub async fn check_hive_rules(
    hive: String,
    model: String,
    effort: String,
    tool: Option<String>,
) -> Result<RulesCheck, String> {
    let choice = ModelChoice {
        tool: tool_or_chosen(tool).await?,
        model,
        effort,
    };
    with_hivectl(move |client| join::check_hive_rules(client, &hive, &choice)).await
}

/// `tool`, or without one the AI tool Forager lends.
async fn tool_or_chosen(tool: Option<String>) -> Result<String, String> {
    match tool {
        Some(tool) => Ok(tool),
        None => Ok(get_service_state().await?.tool),
    }
}

/// The models Forager offers for `tool`, or without one for the chosen AI
/// tool, that the hive accepts.
#[tauri::command]
pub async fn offered_models(hive: String, tool: Option<String>) -> Result<ModelOffer, String> {
    let tool = tool_or_chosen(tool).await?;
    with_hivectl(move |client| join::offered_models_for(client, &hive, &tool)).await
}

/// The consent statement, the words of its confirmation and its number.
#[tauri::command]
pub async fn consent_statement() -> Result<ConsentStatement, String> {
    Ok(ConsentStatement {
        points: join::CONSENT_STATEMENT.iter().map(|p| p.to_string()).collect(),
        confirmation: join::CONSENT_CONFIRMATION.to_string(),
        statement: join::CONSENT_STATEMENT_NUMBER,
    })
}

#[derive(serde::Serialize)]
pub struct ConsentStatement {
    points: Vec<String>,
    confirmation: String,
    statement: u32,
}
