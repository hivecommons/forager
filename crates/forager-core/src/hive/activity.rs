//! The tasks a contributor finished on a hive, from the hive's own public
//! `GET /api/contribute/runs`. The hive keeps the list, so it also has what
//! was done while the window was closed and by relays Forager does not run.

use crate::hive::HiveError;
use crate::hive::hivectl::auth::{self, GitHubLogin};
use crate::state::HiveRef;
use serde::Serialize;
use serde_json::Value;
use std::future::Future;
use std::time::Duration;

/// How long the hive has to answer.
const ANSWER_LIMIT: Duration = Duration::from_secs(15);

/// The most tasks asked for, which is also the most a hive gives.
const MOST_TASKS: usize = 500;

/// The largest answer that is read. [`MOST_TASKS`] full records fit well.
const MOST_BYTES: usize = 4 * 1024 * 1024;

/// The longest period asked for, in days.
const MOST_DAYS: u16 = 30;

/// A contributor's finished tasks, or why they cannot be shown.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Activity {
    /// No hive is chosen.
    NoHive,
    /// Nobody is signed in to GitHub, so there is no name to ask for.
    SignedOut { hive: String },
    /// There is a sign-in, and GitHub did not confirm whose it is.
    SignInUnverified { hive: String },
    /// The hive gave no usable answer.
    NoAnswer { hive: String },
    /// The hive answered. `more` says that it may have older tasks of the
    /// same period, beyond the most it gives.
    Tasks {
        hive: String,
        tasks: Vec<FinishedTask>,
        more: bool,
    },
}

/// One finished task, in the terms the window shows.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct FinishedTask {
    /// When it ended, as the hive wrote it (RFC 3339), or empty.
    pub ended_at: String,
    /// The repository, `owner/name`, and the number of the issue or pull
    /// request, when the hive gives them.
    pub repository: Option<String>,
    pub number: Option<u64>,
    pub result: TaskResult,
    /// The task was to work on a pull request that was there already.
    pub rework: bool,
    /// Whether a change was pushed. `None` is unknown.
    pub pushed: Option<bool>,
    /// The task opened a pull request, and the hive has seen it on GitHub.
    pub opened_pull_request: bool,
    /// The pull requests to link to.
    pub pull_requests: Vec<PullRequest>,
    /// Why it ended as it did: Forager's words, or one short line from the
    /// relay, which is untrusted text.
    pub why: Option<String>,
    pub seconds: Option<u64>,
    pub model: Option<String>,
    pub effort: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TaskResult {
    Finished,
    /// It ended by itself and there is nothing to show for it.
    NoResult,
    HandedBack,
    Failed,
    /// An outcome this version of Forager does not know.
    Unknown,
}

/// A pull request on github.com. The window builds the address from these two,
/// so an address the hive sends is never opened.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct PullRequest {
    /// `owner/name`.
    pub repository: String,
    pub number: u64,
}

/// The contributor's tasks that ended on `hive` in the last `days` days.
pub async fn activity(_hive: Option<&HiveRef>, _days: u16) -> Activity {
    Activity::NoHive
}

/// [`activity`] for the hive `name` at `base`, with the login from `login`.
async fn read(
    _name: &str,
    _base: Result<String, HiveError>,
    _login: impl Future<Output = GitHubLogin>,
    _days: u16,
) -> Activity {
    Activity::NoHive
}

/// Ask the hive at `base` for the tasks of `login`: the tasks, newest first,
/// and whether there may be more. No error names the login.
async fn ask(
    _base: &str,
    _login: &str,
    _days: u16,
) -> Result<(Vec<FinishedTask>, bool), HiveError> {
    Ok((Vec::new(), false))
}

#[cfg(test)]
mod tests;
