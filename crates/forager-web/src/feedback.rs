//! The commands of the Feedback page, as the window's
//! `src-tauri/src/feedback.rs` answers them. What is being written is kept
//! here, in memory only, so that it is still there after another page was
//! open.

use crate::logging;
use forager_core::feedback::{
    self,
    collect::collect,
    github::{self, Account, GitHub, Message, OpenIssue, Outbox, Outcome},
    remove,
    Draft,
};
use forager_core::service::get_service_state;
use serde::Serialize;
use serde_json::Value;
use std::sync::{LazyLock, Mutex};

/// What the page wrote down, and what came of the report it sent, as the
/// window's `Kept`: in memory only, until this server ends.
#[derive(Default)]
pub struct Kept {
    /// What the page wrote down; only the page reads it.
    page: Mutex<Option<Value>>,
    outbox: Outbox,
}

/// The one `Kept` of this server.
static KEPT: LazyLock<Kept> = LazyLock::new(Kept::default);

/// What a page that opens again goes on from.
#[derive(Serialize)]
pub struct Before {
    page: Option<Value>,
    outcome: Option<Outcome>,
}

pub fn kept_feedback() -> Before {
    Before {
        page: KEPT.page.lock().unwrap().clone(),
        outcome: KEPT.outbox.last(),
    }
}

/// Keep `page` until the server ends, or forget it and the report when it is
/// `None`.
pub fn keep_feedback(page: Option<Value>) {
    if page.is_none() {
        KEPT.outbox.forget();
    }
    *KEPT.page.lock().unwrap() = page;
}

/// The open issues of Forager, asked for without a sign-in. The page compares
/// them with the title itself, so that nothing typed leaves the computer.
pub async fn open_issues() -> Result<Vec<OpenIssue>, String> {
    let issues = GitHub::public().open_issues().await;
    issues.ok_or_else(|| "The open issues could not be read.".into())
}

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

pub async fn feedback_report(title: String, draft: Draft) -> Report {
    let account = github::account().await;
    let facts = if draft.diagnostics {
        let login = match &account {
            Account::SignedIn { login } => Some(login.clone()),
            _ => None,
        };
        let state = get_service_state().await.ok();
        let log = logging::log_dir();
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
pub async fn send_feedback(message: Message) -> Outcome {
    github::send(&KEPT.outbox, message).await
}

/// Look for a report whose answer never came.
pub async fn look_for_feedback() -> Outcome {
    KEPT.outbox.look_again(&GitHub::signed_in().await).await
}

/// Open GitHub's page for a new issue with the report in it, in the person's
/// browser, as the window's opener did. `false` when the text is too long for
/// that, so that it has to be pasted.
pub fn finish_in_browser(title: String, text: String) -> Result<bool, String> {
    let (address, whole) = github::new_issue_page(&title, &text);
    // The report is in the address, so the error is not logged with it.
    crate::launch::open_browser(&address)
        .then_some(whole)
        .ok_or_else(|| "The browser could not be opened.".to_string())
}

#[cfg(test)]
#[path = "feedback_tests.rs"]
mod tests;
