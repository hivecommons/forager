//! The commands of the Feedback page. What is being written is kept here, in
//! memory only, so that it is still there after another page was open.

use crate::service::get_service_state;
use forager_core::feedback::{
    self,
    collect::collect,
    github::{self, Account, GitHub, Message, OpenIssue, Outbox, Outcome},
    remove, Draft,
};
use serde::Serialize;
use serde_json::Value;
use std::sync::Mutex;
use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt;

#[derive(Default)]
pub struct Kept {
    /// What the page wrote down; only the page reads it.
    page: Mutex<Option<Value>>,
    outbox: Outbox,
}

/// What a page that opens again goes on from.
#[derive(Serialize)]
pub struct Before {
    page: Option<Value>,
    outcome: Option<Outcome>,
}

#[tauri::command]
pub fn kept_feedback(kept: State<'_, Kept>) -> Before {
    Before {
        page: kept.page.lock().unwrap().clone(),
        outcome: kept.outbox.last(),
    }
}

/// Keep `page` until the app ends, or forget it and the report when it is
/// `None`.
#[tauri::command]
pub fn keep_feedback(kept: State<'_, Kept>, page: Option<Value>) {
    if page.is_none() {
        kept.outbox.forget();
    }
    *kept.page.lock().unwrap() = page;
}

/// The open issues of Forager, asked for without a sign-in. The page compares
/// them with the title itself, so that nothing typed leaves the computer.
#[tauri::command]
pub async fn open_issues() -> Result<Vec<OpenIssue>, String> {
    let issues = GitHub::public().open_issues().await;
    issues.ok_or_else(|| "The open issues could not be read.".into())
}

#[tauri::command]
pub async fn feedback_account() -> Account {
    github::account().await
}

/// A report as Review first shows it.
#[derive(Serialize)]
pub struct Report {
    title: String,
    text: String,
    account: Account,
}

#[tauri::command]
pub async fn feedback_report(title: String, draft: Draft) -> Report {
    let account = github::account().await;
    let facts = if draft.diagnostics {
        let login = match &account {
            Account::SignedIn { login } => Some(login.clone()),
            _ => None,
        };
        let state = get_service_state().await.ok();
        let log = crate::logging::log_dir();
        Some(collect(state.as_ref(), log.as_deref(), login).await)
    } else {
        None
    };
    Report {
        title: remove::typed(title.trim()),
        text: feedback::report(&draft, facts),
        account,
    }
}

/// Send exactly `message`, once.
#[tauri::command]
pub async fn send_feedback(kept: State<'_, Kept>, message: Message) -> Result<Outcome, ()> {
    Ok(github::send(&kept.outbox, message).await)
}

/// Look for a report whose answer never came.
#[tauri::command]
pub async fn look_for_feedback(kept: State<'_, Kept>) -> Result<Outcome, ()> {
    Ok(kept.outbox.look_again(&GitHub::signed_in().await).await)
}

/// Open GitHub's page for a new issue with the report in it. `false` when the
/// text is too long for that, so that it has to be pasted.
#[tauri::command]
pub async fn finish_in_browser(
    app: AppHandle,
    title: String,
    text: String,
) -> Result<bool, String> {
    let (address, whole) = github::new_issue_page(&title, &text);
    // The report is in the address, so the error is not logged with it.
    let opened = app.opener().open_url(address, None::<&str>);
    opened.map_err(|_| "The browser could not be opened.".to_string())?;
    Ok(whole)
}
