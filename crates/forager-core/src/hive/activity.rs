//! The tasks a contributor finished on a hive, from the hive's own public
//! `GET /api/contribute/runs`. The hive keeps the list, so it also has what
//! was done while the window was closed and by relays Forager does not run.

use crate::hive::HiveError;
use crate::hive::descriptions::is_repository_name;
use crate::hive::hivectl::auth::{self, GitHubLogin};
use crate::hive::address::HiveAddress;
use crate::hive::http::{build_client, one_line};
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
    /// The hive's address is without encryption, which the contributor has
    /// not accepted, so their GitHub name was not sent there.
    HttpNotAccepted { hive: String },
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
/// With `http_unaccepted`, the GitHub name is neither looked up nor sent.
pub async fn activity(hive: Option<&HiveRef>, http_unaccepted: bool, days: u16) -> Activity {
    match hive {
        None => Activity::NoHive,
        Some(hive) if http_unaccepted => Activity::HttpNotAccepted {
            hive: hive.hive_name.clone(),
        },
        Some(hive) => {
            let base = HiveAddress::parse(&hive.hub_url).map(|address| address.base());
            read(&hive.hive_name, base, auth::github_login(), days).await
        }
    }
}

/// [`activity`] for the hive `name` at `base`, with the login from `login`.
async fn read(
    name: &str,
    base: Result<String, HiveError>,
    login: impl Future<Output = GitHubLogin>,
    days: u16,
) -> Activity {
    let hive = name.to_string();
    let login = match login.await {
        GitHubLogin::SignedIn(login) => login,
        GitHubLogin::SignedOut => return Activity::SignedOut { hive },
        GitHubLogin::Unverified => return Activity::SignInUnverified { hive },
    };
    let answer = match base {
        Ok(base) => ask(&base, &login, days).await,
        Err(e) => Err(e),
    };
    match answer {
        Ok((tasks, more)) => Activity::Tasks { hive, tasks, more },
        Err(e) => {
            tracing::warn!("{name} did not list the finished tasks: {e}");
            Activity::NoAnswer { hive }
        }
    }
}

/// Whether `login` can be a GitHub login. The hive answers a request without
/// one with everybody's tasks, so nothing is asked unless this holds.
fn is_login(login: &str) -> bool {
    let allowed = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
    !login.is_empty() && login.len() <= 100 && login.chars().all(allowed)
}

/// Ask the hive at `base` for the tasks of `login`: the tasks, newest first,
/// and whether there may be more. No error names the login.
async fn ask(base: &str, login: &str, days: u16) -> Result<(Vec<FinishedTask>, bool), HiveError> {
    if !is_login(login) {
        return Err(HiveError::Other("there is no usable GitHub login".into()));
    }
    // The address has the login in it.
    let failed = |e: reqwest::Error| HiveError::HttpFailed(e.without_url().to_string());
    let mut response = build_client()?
        .get(format!("{base}/api/contribute/runs"))
        .query(&[
            ("username", login),
            ("days", &days.clamp(1, MOST_DAYS).to_string()),
            ("limit", &MOST_TASKS.to_string()),
        ])
        .timeout(ANSWER_LIMIT)
        .send()
        .await
        .map_err(failed)?;
    // A redirect ends here too: it is not followed.
    if !response.status().is_success() {
        return Err(HiveError::HttpFailed(format!("HTTP {}", response.status())));
    }
    let mut body = Vec::new();
    while let Some(part) = response.chunk().await.map_err(failed)? {
        if body.len() + part.len() > MOST_BYTES {
            return Err(HiveError::HttpFailed("the answer is too large".into()));
        }
        body.extend_from_slice(&part);
    }
    let answer: Value =
        serde_json::from_slice(&body).map_err(|e| HiveError::JsonParseFailed(e.to_string()))?;
    let runs = answer
        .get("runs")
        .and_then(Value::as_array)
        .ok_or_else(|| HiveError::JsonParseFailed("the answer has no runs".into()))?;
    let tasks = runs.iter().filter_map(|run| finished_task(run, login));
    Ok((tasks.collect(), runs.len() >= MOST_TASKS))
}

/// One record of the hive (`TaskRunRecord` in hive's
/// `src/pkg/dashboard/task_run_log.go`) as a task, or `None` when it is not
/// the work of `login`. Anything missing or unknown is left out.
fn finished_task(run: &Value, login: &str) -> Option<FinishedTask> {
    let text = |key: &str| run.get(key).and_then(Value::as_str).unwrap_or("").trim();
    let is = |key: &str| run.get(key).and_then(Value::as_bool) == Some(true);
    if !text("username").eq_ignore_ascii_case(login) {
        return None;
    }

    let rework = text("kind") == "fix-pr";
    let pushed = match text("fix_push") {
        _ if !rework => (text("completion_signal") == "head_pushed").then_some(true),
        "pushed" => Some(true),
        "not_pushed" | "refused" => Some(false),
        _ => None,
    };
    let result = match text("outcome") {
        // A repair that the verdict ended without a change: the pull request
        // was fine as it was, which is a task finished, not one without a
        // result.
        "completed" if rework && no_change_needed(run) => TaskResult::Finished,
        "completed" if is("no_result") || (rework && pushed == Some(false)) => TaskResult::NoResult,
        "completed" => TaskResult::Finished,
        "abandoned" => TaskResult::HandedBack,
        "failed" | "blocked" => TaskResult::Failed,
        _ => TaskResult::Unknown,
    };
    let opened = result == TaskResult::Finished && !rework && is("pr_verified");
    let pull_requests = if rework {
        let named = run.get("fix_prs").and_then(Value::as_array);
        let names = named.into_iter().flatten().filter_map(Value::as_str);
        names.filter_map(pull_request_named).collect()
    } else if opened {
        pull_request_at(text("pr_url")).into_iter().collect()
    } else {
        Vec::new()
    };
    let why = match result {
        // A task that finished without a pull request, and a repair that
        // finished without a change, both say why the hive's verdict tells.
        TaskResult::Finished if !opened && (!rework || pushed == Some(false)) => {
            no_pull_request(run)
        }
        TaskResult::HandedBack => match text("abandon_cause") {
            "handback" => Some("the relay asked for other work".into()),
            "disconnect" => Some("the relay lost its connection".into()),
            _ => None,
        },
        TaskResult::Failed => failure(run),
        _ => None,
    };
    let seconds = run.get("duration_s").and_then(Value::as_f64);

    Some(FinishedTask {
        ended_at: Some(text("ts"))
            .filter(|ts| ts.len() <= 40)
            .unwrap_or("")
            .into(),
        repository: repository(text("repo")),
        number: run.get("number").and_then(Value::as_u64).filter(|n| *n > 0),
        result,
        rework,
        pushed,
        opened_pull_request: opened,
        pull_requests,
        why,
        seconds: seconds.filter(|s| *s > 0.0).map(|s| s as u64),
        model: one_line(text("model")),
        // hive's word for an effort that the relay does not know.
        effort: one_line(text("effort")).filter(|effort| effort != "default"),
    })
}

/// Whether a repair ended with the verdict that no change was needed: it
/// pushed nothing because the pull request was fine as it was. A push that
/// was refused is a failure instead, not this.
fn no_change_needed(run: &Value) -> bool {
    let text = |key: &str| run.get(key).and_then(Value::as_str).unwrap_or("").trim();
    text("verdict") == "no_work_needed" && text("fix_push") == "not_pushed"
}

/// Why a task that finished with nothing to show says it did, when the hive
/// says: one without a pull request, or a repair without a change.
fn no_pull_request(run: &Value) -> Option<String> {
    let text = |key: &str| run.get(key).and_then(Value::as_str).unwrap_or("").trim();
    match text("verdict") {
        "no_work_needed" if text("verdict_reason_kind") == "already_done" => {
            Some("already fixed".into())
        }
        "no_work_needed" => {
            one_line(text("verdict_reason")).or_else(|| Some("no change was needed".into()))
        }
        "blocked" => Some("it waits for something outside the repository".into()),
        "needs_decision" => Some("a maintainer has to decide first".into()),
        "wrong_base" => Some("the change belongs on another branch".into()),
        _ => None,
    }
}

/// Why a task failed: the hive's own code for it in words, or else what the
/// relay wrote.
fn failure(run: &Value) -> Option<String> {
    let text = |key: &str| run.get(key).and_then(Value::as_str).unwrap_or("").trim();
    if text("outcome") == "blocked" {
        return Some("GitHub refused the push".into());
    }
    let known = match text("failure_reason") {
        "cli_exit_before_first_turn" => "the AI tool ended before it started to work",
        "auth_required" | "missing_credentials" => "the AI tool was not signed in",
        "quota_or_rate_limit" => "the AI account had no usage left",
        "provider_5xx" => "the AI provider had a problem",
        "idle_timeout" => "the AI tool did nothing for too long",
        "container_or_toolchain" => "the container could not run the work",
        "memory_limit" => "the container ran out of memory",
        _ => return one_line(text("reason")),
    };
    Some(known.into())
}

/// `name` when it is a GitHub `owner/name`.
fn repository(name: &str) -> Option<String> {
    (name.len() <= 140 && is_repository_name(name)).then(|| name.to_string())
}

/// The pull request `name` (`owner/name`) has as `number`.
fn pull_request(name: &str, number: &str) -> Option<PullRequest> {
    let digits = number.chars().all(|c| c.is_ascii_digit());
    Some(PullRequest {
        repository: repository(name)?,
        number: number.parse().ok().filter(|n| digits && *n > 0)?,
    })
}

/// The pull request written `owner/name#number`.
fn pull_request_named(text: &str) -> Option<PullRequest> {
    let (name, number) = text.trim().rsplit_once('#')?;
    pull_request(name, number)
}

/// The pull request at `address`, when that is exactly the address of one on
/// `https://github.com`.
fn pull_request_at(address: &str) -> Option<PullRequest> {
    let path = address.strip_prefix("https://github.com/")?;
    let (name, number) = path.trim_end_matches('/').split_once("/pull/")?;
    pull_request(name, number)
}

#[cfg(test)]
mod tests;
