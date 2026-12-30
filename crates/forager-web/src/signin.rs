//! The sign-ins of the first-run page, as the window's
//! `src-tauri/src/commands.rs` runs them: one at a time, the GitHub sign-in
//! cancellable while it waits for the person, and the page asked for the
//! code Claude Code's sign-in shows on its own page.
//!
//! What a sign-in tells the page goes to the channel the page gave with its
//! command, as the window's progress channel did. The browser is opened by
//! this program, as the window's opener did.
//!
//! A browser does not tell the server when the page that began a sign-in is
//! closed or reloaded, as the window's `page_left` did. So the wait for
//! Claude Code's code ends by itself after [`CODE_WAIT`], and the GitHub
//! sign-in ends with the device code GitHub gave, whose life GitHub bounds.

use crate::setup::{self, GITHUB_FALLBACK, CLAUDE_FALLBACK};
use forager_core::hive::Hive;
use forager_core::hive::hivectl::{HivectlClient, auth::{self, AuthCapabilities}};
use forager_core::settings::hivectl_path;
use forager_core::signin::github;
use serde::Serialize;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::oneshot;

type CodeReply = oneshot::Sender<Option<String>>;

/// How the page's channel hears what a sign-in does, by the id the page gave
/// it (`crate::server` sends it as a `forager://channel` event).
pub type Progress = Arc<dyn Fn(SignInEvent) + Send + Sync>;

/// What a sign-in tells the page, as the window's `SignInEvent`.
#[derive(Clone, Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum SignInEvent {
    GithubStarted { attempt_id: u32 },
    GithubSaving,
    DeviceCode { code: String },
    NeedCode { prompt_id: u32 },
}

/// The sign-ins of the pages, as the window's `SignInState`.
#[derive(Default)]
pub struct SignInState {
    active: tokio::sync::Mutex<()>,
    github_cancel: std::sync::Mutex<Option<(u32, oneshot::Sender<()>)>>,
    claude_prompt: std::sync::Mutex<Option<(u32, CodeReply)>>,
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

/// The one sign-in state of this server, as the window's one `SignInState`.
static SIGN_IN: std::sync::LazyLock<SignInState> = std::sync::LazyLock::new(SignInState::default);

/// The setup checks, installing hivectl and Start's run of the checks, one
/// at a time, as the window's `checking` lock kept them.
pub static CHECKING: std::sync::LazyLock<tokio::sync::Mutex<()>> =
    std::sync::LazyLock::new(|| tokio::sync::Mutex::new(()));

/// How long the page has to answer the prompt for Claude Code's code. The
/// window learned from the page itself when it could no longer answer; a
/// browser does not say, so after this the sign-in is taken back instead.
const CODE_WAIT: Duration = Duration::from_secs(5 * 60);

/// Run the GitHub sign-in, telling `progress` what happens. Returns whether
/// it was completed, rather than cancelled.
pub async fn github(progress: Progress) -> Result<bool, String> {
    let attempt_id: u32 = rand::random();
    let started = progress.clone();
    let shown = progress.clone();
    let saving = progress;
    SIGN_IN
        .github_sign_in(
            attempt_id,
            async {
                started(SignInEvent::GithubStarted { attempt_id });
                let client_id = setup::github_client_id();
                if !AuthCapabilities::detect_with(hivectl_path().as_deref())
                    .await
                    .supports("github.sign_in_stdin")
                {
                    return Err(GITHUB_FALLBACK.into());
                }

                let token = github::authorize(&client_id, |code| {
                    shown(SignInEvent::DeviceCode { code: code.into() });
                    open_browser(github::VERIFICATION_URL)
                })
                .await?;
                Ok(Some(token))
            },
            async |token| {
                saving(SignInEvent::GithubSaving);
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

/// Take back the GitHub sign-in `attempt_id` names, as the window's cancel.
pub fn cancel_github(attempt_id: u32) {
    SIGN_IN.cancel_github(Some(attempt_id));
}

/// Run the Claude Code sign-in, asking the page, through `progress`, for the
/// code its page shows.
pub async fn claude(progress: Progress) -> Result<(), String> {
    let _active = SIGN_IN
        .active
        .try_lock()
        .map_err(|_| "A sign-in is already in progress.")?;
    if !AuthCapabilities::detect_with(hivectl_path().as_deref())
        .await
        .supports("ai_login.claude")
    {
        return Err(CLAUDE_FALLBACK.into());
    }

    let result = auth::sign_in_claude_with(
        hivectl_path().as_deref(),
        open_browser,
        || async {
            let (send, receive) = oneshot::channel();
            let prompt_id: u32 = rand::random();
            *SIGN_IN.claude_prompt.lock().unwrap() = Some((prompt_id, send));
            progress(SignInEvent::NeedCode { prompt_id });
            answer_of(receive, CODE_WAIT).await
        },
    )
    .await;
    SIGN_IN.claude_prompt.lock().unwrap().take();
    result
}

/// The page's answer to a prompt, or `None` when it never came: the prompt
/// was closed, the page is gone, or `wait` has passed.
async fn answer_of(receive: oneshot::Receiver<Option<String>>, wait: Duration) -> Option<String> {
    match tokio::time::timeout(wait, receive).await {
        Ok(code) => code.ok().flatten(),
        Err(_) => None,
    }
}

/// Answer the prompt `prompt_id` with `code`, as the window's
/// `submit_claude_code`: an expired prompt refuses the answer.
pub fn submit_code(prompt_id: u32, code: Option<String>) -> Result<(), &'static str> {
    let expired = "The Claude Code prompt expired. Start sign-in again.";
    let mut prompt = SIGN_IN.claude_prompt.lock().unwrap();
    if !prompt.as_ref().is_some_and(|(id, _)| *id == prompt_id) {
        return Err(expired);
    }
    let (_, sender) = prompt.take().ok_or(expired)?;
    sender.send(code).map_err(|_| expired)
}

/// Open the person's browser at `url`, as the window's opener did. The
/// callbacks of `forager-core` take a fixed error text, so the cause is only
/// logged.
fn open_browser(url: &str) -> Result<(), &'static str> {
    crate::launch::open_browser(url)
        .then_some(())
        .ok_or("Could not open the browser for sign-in.")
}

#[cfg(test)]
#[path = "signin_tests.rs"]
mod tests;
