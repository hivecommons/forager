//! The commands a page calls, as the window process answers them in
//! `src-tauri/src/commands.rs`.
//!
//! A page names a command and gives its arguments as the window's pages do,
//! with camelCase names. Most commands pass on to the background service or
//! to `forager-core`, as in the window. The ones that in the window open
//! another window, open the browser or move the main window answer with what
//! the page does instead (an [`Action`]), which `ui/tauri.ts` carries out in
//! the browser: there is no window to move from here.

use forager_core::{
    feedback::{github::Message, Draft},
    hive::{Hive, activity, descriptions, hivectl::{HivectlClient, download}, http},
    join::{self, HubHive, ModelChoice},
    protocol::Command,
    service::{
        client::{refusal_code, send_command_after},
        end_service, get_service_state, send_command, socket,
    },
    settings::{RelayLimits, hivectl_path},
    state::{CheckResult, ForagerState},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

/// The hub whose hives are listed unless `FORAGER_HUB_URL` names another.
const DEFAULT_HUB: &str = "https://hive.hivecommons.dev";

/// The help pages `scripts/build-help.mjs` builds from `docs/`.
const HELP_PAGES: [&str; 4] = [
    "getting-started",
    "troubleshooting",
    "permissions",
    "what-you-agreed-to",
];

/// Every command the browser version answers, on one of its two origins:
/// these on the origin of the pages, and the four commands of a session tab
/// (`crate::session::OWN_COMMANDS`) on the session origin, which answers
/// nothing else. `commands_tests.rs` checks the list against the window's in
/// `src-tauri/src/main.rs`.
pub const COMMANDS: &[&str] = &[
    "get_state",
    "restart_service",
    "run_setup_checks_cmd",
    "install_hivectl",
    "sign_in_github",
    "cancel_github_sign_in",
    "sign_in_claude_code",
    "submit_claude_code",
    "start_contributing",
    "pause",
    "resume",
    "set_no_new_tasks",
    "quit",
    "keep_contributing",
    "dismiss_relay",
    "dismiss_not_started_again",
    "quit_forager",
    "update_settings",
    "set_relay_role",
    "set_relay_model",
    "set_default_model",
    "tool_models",
    "set_tool",
    "set_limits",
    "computer",
    "set_task_limit",
    "set_tool_key",
    "remove_tool_key",
    "set_tool_address",
    "add_relay",
    "edit_relay",
    "remove_relay",
    "join_hive",
    "give_consent",
    "default_hub",
    "list_hub_hives",
    "find_hive",
    "accept_http",
    "describe_hives",
    "open_hive_list",
    "joined_hives",
    "finished_tasks",
    "build_commit",
    "check_hive_rules",
    "offered_models",
    "consent_statement",
    "open_on_github",
    "open_permissions",
    "open_help",
    "proceed_to_consent",
    "show_settings",
    "close_permissions_window",
    "open_session",
    "session_view",
    "take_control",
    "session_keys",
    "let_go",
    "kept_feedback",
    "keep_feedback",
    "open_issues",
    "feedback_account",
    "feedback_report",
    "send_feedback",
    "look_for_feedback",
    "finish_in_browser",
];

/// The command of Tauri itself that Preferences calls for the version. The
/// window registers no command for it, so it is not in [`COMMANDS`].
const VERSION: &str = "plugin:app|version";

/// What the page does with a command's answer, in place of what the window
/// process did itself. Sent as `{"action": …}`.
#[derive(Debug, PartialEq, Serialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Action {
    /// Open `url` in a new tab: a page on the web, or one of Forager's.
    Open { url: String, name: Option<String> },
    /// Show Forager's page `url` in this tab instead.
    Navigate { url: String },
    /// Close this tab, as the window closed itself.
    Close,
}

/// Where the server sends what a command's channel is given, by the
/// channel's id. `crate::server` passes it to every tab, whose page knows
/// its own channels by the random ids it gave them.
pub type ChannelSend = std::sync::Arc<dyn Fn(&str, Value) + Send + Sync>;

/// Run the command `name` with the arguments `args`, on the origin of
/// Forager's pages. The commands of a session tab are answered by
/// `crate::session`, on its own origin.
pub async fn run(
    name: &str,
    args: Value,
    app: &std::sync::Arc<crate::server::App>,
) -> Result<Value, String> {
    let a = Args(args);
    match name {
        "get_state" => state(get_service_state().await),
        "restart_service" => {
            // Through `crate::watch`, as the window's restart: the count of
            // consecutive starts begins again, and nothing starts once
            // Forager is quitting.
            crate::watch::restart_service().await?;
            Ok(Value::Null)
        }
        "run_setup_checks_cmd" => {
            // One run of the checks at a time, and no run beside a sign-in,
            // as the window's `checking` lock kept them.
            let _checking = crate::signin::CHECKING.lock().await;
            let view = crate::setup::run_setup_checks_with(hivectl_path().as_deref()).await;
            crate::watch::ensure_service().await?;
            service(Command::UpdateSetup {
                checks: view.checks.clone(),
            })
            .await?;
            Ok(json!(view))
        }
        "install_hivectl" => {
            let _checking = crate::signin::CHECKING.lock().await;
            download::install().await.map(|_| Value::Null)
        }
        "sign_in_github" => {
            let progress = progress(&a, app)?;
            Ok(json!(crate::signin::github(progress).await?))
        }
        "cancel_github_sign_in" => {
            crate::signin::cancel_github(a.get("attemptId")?);
            Ok(Value::Null)
        }
        "sign_in_claude_code" => {
            let progress = progress(&a, app)?;
            crate::signin::claude(progress).await.map(|_| Value::Null)
        }
        "submit_claude_code" => crate::signin::submit_code(a.get("promptId")?, a.opt("code")?)
            .map(|_| Value::Null)
            .map_err(|e| e.to_string()),
        "start_contributing" => {
            // The setup checks run first, as the window's Start does: a hive
            // is not asked for work before the computer can do it.
            let relay = a.opt("relay")?;
            let resume = a.opt::<bool>("resume")?.unwrap_or(false);
            let checks = async {
                let _checking = crate::signin::CHECKING.lock().await;
                let view = crate::setup::run_setup_checks_with(hivectl_path().as_deref()).await;
                crate::watch::ensure_service().await?;
                send_command(Command::UpdateSetup {
                    checks: view.checks.clone(),
                })
                .await
                .map(|_| ())
            };
            let start = if resume {
                Command::ResumeLending
            } else {
                Command::Start { relay }
            };
            state(send_command_after(&socket::default_dir(), checks, start).await)
        }
        "pause" => {
            service(Command::Pause {
                relay: a.opt("relay")?,
            })
            .await
        }
        "resume" => {
            service(Command::Resume {
                relay: a.opt("relay")?,
            })
            .await
        }
        "set_no_new_tasks" => {
            let relay = a.opt("relay")?;
            service(if a.get("enabled")? {
                Command::NoNewTasks { relay }
            } else {
                Command::AllowNewTasks { relay }
            })
            .await
        }
        "quit" => {
            service(Command::Quit {
                finish_first: a.get("finishFirst")?,
                relay: a.opt("relay")?,
            })
            .await
        }
        "keep_contributing" => {
            service(Command::KeepContributing {
                relay: a.opt("relay")?,
            })
            .await
        }
        "dismiss_relay" => {
            service(Command::Dismiss {
                relay: a.get("relay")?,
            })
            .await
        }
        "dismiss_not_started_again" => service(Command::DismissNotStartedAgain).await,
        "quit_forager" => quit_forager(a.get("finishFirst")?, a.get("anyway")?).await,
        // Starting at login belongs to the installed program: its window saves
        // the choice through the service, the only writer of the settings
        // file. A page in the browser sends none.
        "update_settings" => {
            service(Command::UpdateSettings {
                quota_reserve_percent: a.opt("quotaReservePercent")?,
                start_at_login: None,
                skin: a.opt("skin")?,
            })
            .await
        }
        "set_relay_role" => {
            service(Command::SetRole {
                role: a.opt("role")?,
                relay: a.opt("relay")?,
            })
            .await
        }
        "set_relay_model" => {
            service(Command::SetModel {
                hive: a.get("hive")?,
                model: a.get("model")?,
                effort: a.get("effort")?,
            })
            .await
        }
        "set_default_model" => {
            service(Command::SetDefaultModel {
                model: a.get("model")?,
                effort: a.get("effort")?,
            })
            .await
        }
        "tool_models" => Ok(json!(forager_core::tools::models_for(
            &a.get::<String>("tool")?
        ))),
        "set_tool" => {
            service(Command::SetTool {
                hive: a.opt("hive")?,
                tool: a.get("tool")?,
            })
            .await
        }
        "set_limits" => {
            service(Command::SetLimits {
                hive: a.opt("hive")?,
                limits: a.get::<RelayLimits>("limits")?,
            })
            .await
        }
        "computer" => Ok(json!(forager_core::computer::read())),
        "set_task_limit" => {
            service(Command::SetTaskLimit {
                tool: a.get("tool")?,
                limit: a.get("limit")?,
            })
            .await
        }
        "set_tool_key" => {
            service(Command::SetToolKey {
                tool: a.get("tool")?,
                name: a.get("name")?,
                key: a.get("key")?,
                address: Some(a.get("address")?),
            })
            .await
        }
        "remove_tool_key" => {
            service(Command::RemoveToolKey {
                tool: a.get("tool")?,
                name: a.get("name")?,
            })
            .await
        }
        "set_tool_address" => {
            service(Command::SetToolAddress {
                tool: a.get("tool")?,
                address: a.get("address")?,
            })
            .await
        }
        "add_relay" => {
            service(Command::AddRelay {
                name: a.get("name")?,
                role: a.opt("role")?,
                model: a.get("model")?,
                effort: a.get("effort")?,
                tool: a.opt("tool")?,
            })
            .await
        }
        "edit_relay" => {
            service(Command::EditRelay {
                name: a.get("name")?,
                role: a.opt("role")?,
                model: a.get("model")?,
                effort: a.get("effort")?,
                limits: a.get("limits")?,
                copies: a.opt("copies")?,
            })
            .await
        }
        "remove_relay" => {
            service(Command::RemoveRelay {
                name: a.get("name")?,
            })
            .await
        }
        "join_hive" => {
            service(Command::JoinHive {
                hub: a.get("hub")?,
                address: a.opt("address")?,
                hive: a.get("hive")?,
            })
            .await
        }
        "accept_http" => {
            service(Command::AcceptHttp {
                hive: a.get("hive")?,
                address: a.get("address")?,
            })
            .await
        }
        "give_consent" => {
            service(Command::GiveConsent {
                statement: a.get("statement")?,
            })
            .await
        }
        "default_hub" => Ok(json!(default_hub())),
        "list_hub_hives" => {
            let hub: String = a.get("hub")?;
            with_hivectl(move |client| {
                let mut hives = join::hub_hives(client, &hub)?;
                descriptions::fill_descriptions(hives.iter_mut().map(|hive| &mut hive.listing));
                Ok(hives)
            })
            .await
        }
        "find_hive" => {
            let address: String = a.get("address")?;
            let accepted = get_service_state().await?.http_accepted;
            with_hivectl(move |client| join::find_hive(client, &address, &accepted)).await
        }
        "describe_hives" => {
            let hives: Vec<HubHive> = a.get("hives")?;
            let id = a.channel("found")?;
            let to_tabs = app.clone();
            let channel: ChannelSend = std::sync::Arc::new(
                move |id: &str, message: Value| {
                    to_tabs.publish("forager://channel", json!({ "id": id, "message": message }));
                },
            );
            tokio::task::spawn_blocking(move || {
                let listings: Vec<_> = hives.into_iter().map(|hive| hive.listing).collect();
                descriptions::look_up_descriptions(&listings, move |index, description| {
                    channel(&id, json!({ "index": index, "description": description }));
                });
            })
            .await
            .map_err(|e| e.to_string())?;
            Ok(Value::Null)
        }
        "open_hive_list" => {
            let base = http::http_base(&a.get::<String>("hub")?).map_err(|e| e.to_string())?;
            action(Action::Open {
                url: format!("{base}/#hives"),
                name: None,
            })
        }
        "joined_hives" => with_hivectl(|client| client.joined_hives()).await,
        VERSION => Ok(json!(env!("CARGO_PKG_VERSION"))),
        "build_commit" => Ok(json!(forager_core::version::build_commit())),
        "finished_tasks" => {
            let days: u16 = a.get("days")?;
            let state = get_service_state().await?;
            Ok(json!(
                activity::activity(state.hive.as_ref(), state.http_unaccepted, days).await
            ))
        }
        "check_hive_rules" => {
            let hive: String = a.get("hive")?;
            let choice = ModelChoice {
                tool: tool_or_chosen(a.opt("tool")?).await?,
                model: a.get("model")?,
                effort: a.get("effort")?,
            };
            with_hivectl(move |client| join::check_hive_rules(client, &hive, &choice)).await
        }
        "offered_models" => {
            let hive: String = a.get("hive")?;
            let tool = tool_or_chosen(a.opt("tool")?).await?;
            with_hivectl(move |client| join::offered_models_for(client, &hive, &tool)).await
        }
        "consent_statement" => Ok(json!({
            "points": join::CONSENT_STATEMENT,
            "confirmation": join::CONSENT_CONFIRMATION,
            "statement": join::CONSENT_STATEMENT_NUMBER,
        })),
        "open_on_github" => {
            let url = issue_address(&a.get::<String>("repository")?, &a.get::<String>("number")?)?;
            action(Action::Open { url, name: None })
        }
        "open_permissions" => action(Action::Open {
            url: "/permissions.html".into(),
            name: Some("permissions".into()),
        }),
        "open_help" => {
            let path = help_path(
                &a.get::<String>("page")?,
                a.opt::<String>("section")?.as_deref(),
            )?;
            action(Action::Open {
                url: format!("/{path}"),
                name: Some("help".into()),
            })
        }
        "proceed_to_consent" => {
            // The hive a link named, which the Welcome page passes on so
            // that the person the link brought lands on it (`crate::link`).
            let hive = a.opt::<String>("hive")?;
            let next = after_welcome(&get_service_state().await, hive.as_deref());
            action(Action::Navigate {
                url: format!("/{next}"),
            })
        }
        "show_settings" => action(Action::Open {
            url: "/settings.html".into(),
            name: Some("settings".into()),
        }),
        "close_permissions_window" => action(Action::Close),
        "open_session" => crate::session::open(a.opt("relay")?, app).await,
        "kept_feedback" => Ok(json!(crate::feedback::kept_feedback())),
        "keep_feedback" => {
            crate::feedback::keep_feedback(a.opt("page")?);
            Ok(Value::Null)
        }
        "open_issues" => crate::feedback::open_issues().await.map(|issues| json!(issues)),
        "feedback_account" => Ok(json!(crate::feedback::feedback_account().await)),
        "feedback_report" => Ok(json!(
            crate::feedback::feedback_report(a.get::<String>("title")?, a.get::<Draft>("draft")?)
                .await
        )),
        "send_feedback" => Ok(json!(
            crate::feedback::send_feedback(a.get::<Message>("message")?).await
        )),
        "look_for_feedback" => Ok(json!(crate::feedback::look_for_feedback().await)),
        "finish_in_browser" => crate::feedback::finish_in_browser(a.get("title")?, a.get("text")?)
            .map(|whole| json!(whole)),
        _ => Err(format!("Forager in the browser cannot do {name:?} yet.")),
    }
}

/// The channel the page gave as `progress` with a sign-in command, for
/// `crate::signin` to tell what happens.
fn progress(
    a: &Args,
    app: &std::sync::Arc<crate::server::App>,
) -> Result<crate::signin::Progress, String> {
    let id = a.channel("progress")?;
    let to_tabs = app.clone();
    Ok(std::sync::Arc::new(move |event| {
        to_tabs.publish("forager://channel", json!({ "id": id, "message": event }));
    }))
}

/// The arguments of one call.
struct Args(Value);

impl Args {
    fn opt<T: DeserializeOwned>(&self, name: &str) -> Result<Option<T>, String> {
        match self.0.get(name) {
            None | Some(Value::Null) => Ok(None),
            Some(value) => T::deserialize(value)
                .map(Some)
                .map_err(|e| format!("The argument {name} is not right: {e}")),
        }
    }

    fn get<T: DeserializeOwned>(&self, name: &str) -> Result<T, String> {
        self.opt(name)?
            .ok_or_else(|| format!("The argument {name} is missing."))
    }

    /// The id of the channel the page gave as `name`, which `ui/tauri.ts`
    /// sends as `{"__channel": id}`.
    fn channel(&self, name: &str) -> Result<String, String> {
        #[derive(Deserialize)]
        struct Channel {
            __channel: String,
        }
        Ok(self.get::<Channel>(name)?.__channel)
    }
}

async fn service(command: Command) -> Result<Value, String> {
    state(send_command(command).await)
}

fn state(state: Result<ForagerState, String>) -> Result<Value, String> {
    state.map(|state| json!(state))
}

fn action(action: Action) -> Result<Value, String> {
    Ok(json!(action))
}

fn default_hub() -> String {
    std::env::var("FORAGER_HUB_URL").unwrap_or_else(|_| DEFAULT_HUB.to_string())
}

async fn with_hivectl<T, F>(call: F) -> Result<Value, String>
where
    T: Serialize + Send + 'static,
    F: FnOnce(&HivectlClient) -> Result<T, forager_core::hive::HiveError> + Send + 'static,
{
    tokio::task::spawn_blocking(move || {
        let client = HivectlClient::new(hivectl_path()).map_err(|e| e.to_string())?;
        call(&client)
            .map(|value| json!(value))
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

async fn tool_or_chosen(tool: Option<String>) -> Result<String, String> {
    match tool {
        Some(tool) => Ok(tool),
        None => Ok(get_service_state().await?.tool),
    }
}

/// What ending a service that refused the quit returns.
type EndFuture =
    std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send>>;

/// End a service that refused the quit, the program's way: by the signal a
/// logout sends it.
fn end_by_signal() -> EndFuture {
    Box::pin(async { end_service().await.map_err(|e| e.to_string()) })
}

/// How a service that refused the quit is ended: [`end_by_signal`] in the
/// program, and whatever a test puts here in its place. A test cannot take
/// the real path — its signal aims at whatever answers on the service
/// socket, which in a test is the scripted service of this very process.
static END_SERVICE: std::sync::RwLock<fn() -> EndFuture> =
    std::sync::RwLock::new(end_by_signal as fn() -> EndFuture);

/// Quit Forager, as the window does: the service stops every relay and ends,
/// and this server ends once it has (`crate::server` sees it go). A refusal
/// leaves everything running, unless the contributor quits `anyway`: then a
/// service that cannot take the command is ended by a signal, which ends it
/// without the `Exiting` event, so `crate::watch::leave` is set first — the
/// watcher would read the signal's end as a crash and start the service
/// again, contributing once more after the contributor ended it.
async fn quit_forager(finish_first: bool, anyway: bool) -> Result<Value, String> {
    let answer = send_command(Command::Exit {
        finish_first,
        anyway,
    })
    .await;
    let refused = answer.as_ref().err();
    let starting = refused.is_some_and(|e| refusal_code(e) == Some("START_IN_PROGRESS"));
    if refused.is_some() && anyway && !starting {
        crate::watch::leave();
        // A copy of the pointer, so no lock is held over the await.
        let end = *END_SERVICE.read().unwrap();
        if let Err(e) = end().await {
            tracing::warn!("Quitting without the background service: {e}");
        }
    }
    answer.map(|state| json!(state)).map_err(|e| {
        if refusal_code(&e) == Some("parse_error") {
            "The background service is from an older Forager and cannot quit by itself.".into()
        } else {
            e
        }
    })
}

/// The page after Welcome: the consent statement, until it is agreed to.
/// The hive a link named (`crate::link`) stays named in the address of
/// whichever page comes, so that the Hives page the link leads to still
/// knows it.
fn after_welcome(state: &Result<ForagerState, String>, hive: Option<&str>) -> String {
    let page = match state {
        Ok(state) if state.setup.consent != CheckResult::Ok => "consent.html?from=welcome",
        _ => "choose-hive.html",
    };
    match hive {
        Some(hive) => {
            let join = if page.contains('?') { '&' } else { '?' };
            format!("{page}{join}hive={}", crate::link::encode_query(hive))
        }
        None => page.into(),
    }
}

/// The address on GitHub of the issue or pull request `number` of
/// `repository`, as the window's `issue_address`: anything but `owner/name`
/// and digits is refused, so a page can never use this to open another site.
pub fn issue_address(repository: &str, number: &str) -> Result<String, String> {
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

/// Where a help page is: `help/<page>.html`, with `#<section>` after it, as
/// the window's `help_path`.
pub fn help_path(page: &str, section: Option<&str>) -> Result<String, String> {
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

#[cfg(test)]
#[path = "commands_tests.rs"]
mod tests;
