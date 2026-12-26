//! Sends a report to Forager's issue list with the GitHub sign-in Forager
//! already uses, and reads which issues are open. The repository and the label
//! are constants here: a page can choose neither.

#[cfg(test)]
mod fix_tests;
#[cfg(test)]
mod tests;

use super::{Kind, MOST_CHARACTERS};
use crate::hive::hivectl::auth::{self, Credential, GitHubLogin};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tokio::time::timeout;

const API: &str = "https://api.github.com";
const ISSUES: &str = "repos/hivecommons/forager/issues";
const NEW_ISSUE: &str = "https://github.com/hivecommons/forager/issues/new";
/// Keeps the hive from starting on a design before its mock-up is approved. It
/// is asked for in the request that makes the issue: with a second one the
/// hive could start in between. GitHub leaves it out, without an error, for
/// somebody who may not set labels.
const DESIGN_LABEL: &str = "hold";
/// How long GitHub may take to answer.
const ANSWER_LIMIT: Duration = Duration::from_secs(30);
/// The longest address a browser is given. GitHub refuses a longer one.
const MOST_IN_ADDRESS: usize = 7_000;
const MOST_BYTES: usize = 8 * 1024 * 1024;

/// A report as Review shows it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Message {
    pub kind: Kind,
    pub title: String,
    pub text: String,
    /// The account Review names.
    pub account: String,
}

/// What came of sending a report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Outcome {
    /// It is issue `number`. `held` says whether GitHub set the label a design
    /// waits with.
    Sent { number: u64, held: bool },
    /// It is not on GitHub.
    NotSent { why: String },
    /// GitHub's answer never came, so it may be there. `looked` says whether
    /// the issues were read afterwards and it was not among them.
    Uncertain { looked: bool },
    /// Another press is being sent.
    Sending,
}

fn not_sent(why: impl Into<String>) -> Outcome {
    Outcome::NotSent { why: why.into() }
}

/// The account of Forager's GitHub sign-in, or why there is none to use.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Account {
    SignedIn { login: String },
    SignedOut,
    Unverified,
}

pub async fn account() -> Account {
    match auth::github_login().await {
        GitHubLogin::SignedIn(login) => Account::SignedIn { login },
        GitHubLogin::SignedOut => Account::SignedOut,
        GitHubLogin::Unverified => Account::Unverified,
    }
}

/// An open issue, to compare a new report's title with.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct OpenIssue {
    pub number: u64,
    pub title: String,
}

/// GitHub, with a way to sign in to it.
pub struct GitHub {
    api: String,
    credential: Option<Credential>,
    /// How to run `gh`.
    gh: Box<dyn Fn() -> std::process::Command + Send + Sync>,
    /// How long to wait for an issue to appear when no answer came.
    patience: Duration,
    limit: Duration,
}

struct Answer {
    status: u16,
    /// Too many requests: how many seconds to wait, when GitHub says.
    limited: Option<Option<u64>>,
    body: Value,
}

/// No answer came.
enum Silence {
    /// GitHub was not reached.
    NotSent,
    /// It may have had the request.
    Unknown,
}

impl GitHub {
    /// Without a sign-in, for what everybody can read.
    pub fn public() -> Self {
        Self {
            api: API.into(),
            credential: None,
            gh: Box::new(auth::gh_command),
            patience: Duration::from_secs(3),
            limit: ANSWER_LIMIT,
        }
    }

    /// With the sign-in of [`account`].
    pub async fn signed_in() -> Self {
        Self {
            credential: auth::credential().await.0,
            ..Self::public()
        }
    }

    async fn ask(&self, path: &str, body: Option<&Value>) -> Result<Answer, Silence> {
        match &self.credential {
            Some(Credential::Gh) => self.ask_gh(path, body).await,
            Some(Credential::Token(token)) => self.ask_http(path, body, Some(token)).await,
            None => self.ask_http(path, body, None).await,
        }
    }

    async fn ask_http(
        &self,
        path: &str,
        body: Option<&Value>,
        token: Option<&str>,
    ) -> Result<Answer, Silence> {
        let client = reqwest::Client::builder()
            .user_agent("Forager")
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .timeout(self.limit)
            .build()
            .map_err(|_| Silence::NotSent)?;
        let address = format!("{}/{path}", self.api);
        let mut request = match body {
            Some(body) => client.post(address).json(body),
            None => client.get(address),
        };
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        let silent = |e: reqwest::Error| {
            if e.is_connect() || e.is_builder() {
                Silence::NotSent
            } else {
                Silence::Unknown
            }
        };
        let mut response = request
            .header(reqwest::header::ACCEPT, "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .send()
            .await
            .map_err(silent)?;
        let header = |name: &str| Some(response.headers().get(name)?.to_str().ok()?.to_string());
        let status = response.status().as_u16();
        let limited = limit_in(
            status,
            header("retry-after"),
            header("x-ratelimit-remaining"),
        );
        let mut bytes = Vec::new();
        while let Some(part) = response.chunk().await.map_err(|_| Silence::Unknown)? {
            if bytes.len() + part.len() > MOST_BYTES {
                return Err(Silence::Unknown);
            }
            bytes.extend_from_slice(&part);
        }
        let body = serde_json::from_slice(&bytes).unwrap_or_default();
        Ok(Answer {
            status,
            limited,
            body,
        })
    }

    /// Have the GitHub CLI make the request. The body goes to its standard
    /// input, so neither it nor a token is on a command line, and what it
    /// prints on standard error is not looked at.
    async fn ask_gh(&self, path: &str, body: Option<&Value>) -> Result<Answer, Silence> {
        let mut gh = Command::from((self.gh)());
        gh.args(["api", "--hostname", "github.com", "--include"]);
        gh.args([
            "--method",
            if body.is_some() { "POST" } else { "GET" },
            path,
        ]);
        if body.is_some() {
            gh.args(["--input", "-"]);
        }
        let mut child = gh
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|_| Silence::NotSent)?;
        let mut stdin = child.stdin.take();
        let sent = async move {
            if let (Some(stdin), Some(body)) = (&mut stdin, body) {
                let _ = stdin.write_all(body.to_string().as_bytes()).await;
            }
            drop(stdin);
        };
        let (_, output) = timeout(self.limit, async {
            tokio::join!(sent, child.wait_with_output())
        })
        .await
        .map_err(|_| Silence::Unknown)?;
        let output = output.map_err(|_| Silence::Unknown)?;
        let answer = read_included(&String::from_utf8_lossy(&output.stdout));
        // `gh` is not signed in (4), or is not there (126 and 127).
        let refused = matches!(output.status.code(), Some(4 | 126 | 127));
        answer.ok_or(if refused {
            Silence::NotSent
        } else {
            Silence::Unknown
        })
    }

    /// Make the issue. This sends once and never again by itself.
    async fn create(&self, message: &Message) -> Outcome {
        let mut body = json!({ "title": message.title, "body": message.text });
        if message.kind == Kind::Design {
            body["labels"] = json!([DESIGN_LABEL]);
        }
        let answer = match self.ask(ISSUES, Some(&body)).await {
            Ok(answer) => answer,
            Err(Silence::NotSent) => return not_sent("GitHub could not be reached."),
            Err(Silence::Unknown) => return Outcome::Uncertain { looked: false },
        };
        let said = answer
            .body
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("");
        let limited = said.to_lowercase().contains("rate limit").then_some(None);
        if let Some(wait) = answer.limited.or(limited) {
            let when = match wait {
                Some(seconds) => format!("in {} min", seconds.div_ceil(60).max(1)),
                None => "later".into(),
            };
            return not_sent(format!(
                "GitHub takes no more from this account now. Try again {when}."
            ));
        }
        match answer.status {
            200..=299 => match sent(&answer.body) {
                Some(sent) => sent,
                None => Outcome::Uncertain { looked: false },
            },
            401 => not_sent("GitHub no longer accepts Forager's sign-in. Sign in again."),
            403 => not_sent("GitHub does not let this account report here."),
            301..=308 | 404 => {
                not_sent("GitHub did not find Forager's issue list with this sign-in.")
            }
            410 => not_sent("Forager's issue list is closed."),
            422 => not_sent("GitHub refused this report. Change it, or finish in the browser."),
            400..=499 => not_sent(format!(
                "GitHub refused this report (HTTP {}).",
                answer.status
            )),
            // A server that fails may have made the issue first.
            _ => Outcome::Uncertain { looked: false },
        }
    }

    /// Look for `message` among the newest issues of its account. `Err` when
    /// they cannot be read.
    async fn find(&self, message: &Message) -> Result<Option<Outcome>, ()> {
        let newest = "state=all&sort=created&direction=desc&per_page=30";
        let path = format!("{ISSUES}?creator={}&{newest}", message.account);
        let answer = self.ask(&path, None).await.map_err(|_| ())?;
        let issues = answer
            .body
            .as_array()
            .filter(|_| answer.status == 200)
            .ok_or(())?;
        let same = |issue: &Value, key: &str, text: &str| {
            let there = issue.get(key).and_then(Value::as_str).unwrap_or("");
            there.replace("\r\n", "\n").trim() == text.replace("\r\n", "\n").trim()
        };
        let found = issues.iter().find(|issue| {
            same(issue, "title", &message.title) && same(issue, "body", &message.text)
        });
        Ok(found.and_then(sent))
    }

    /// The open issues, without the pull requests.
    pub async fn open_issues(&self) -> Option<Vec<OpenIssue>> {
        let mut open = Vec::new();
        for page in 1..=2 {
            let path = format!("{ISSUES}?state=open&per_page=100&page={page}");
            let answer = self.ask(&path, None).await.ok()?;
            let issues = answer.body.as_array().filter(|_| answer.status == 200)?;
            for issue in issues
                .iter()
                .filter(|issue| issue.get("pull_request").is_none())
            {
                let title = issue.get("title").and_then(Value::as_str);
                let number = issue.get("number").and_then(Value::as_u64);
                if let (Some(title), Some(number)) = (title, number) {
                    let title = title
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(300)
                        .collect();
                    open.push(OpenIssue { number, title });
                }
            }
            if issues.len() < 100 {
                break;
            }
        }
        Some(open)
    }
}

/// The issue GitHub describes in `issue`, as the outcome of sending it.
fn sent(issue: &Value) -> Option<Outcome> {
    let labels = issue.get("labels").and_then(Value::as_array);
    let named = |label: &Value| label.get("name").and_then(Value::as_str) == Some(DESIGN_LABEL);
    Some(Outcome::Sent {
        number: issue.get("number")?.as_u64()?,
        held: labels.is_some_and(|labels| labels.iter().any(named)),
    })
}

/// Whether an answer says that there were too many requests, with the seconds
/// to wait when it says those too.
fn limit_in(status: u16, wait: Option<String>, left: Option<String>) -> Option<Option<u64>> {
    let wait = wait.and_then(|seconds| seconds.trim().parse().ok());
    let refused = status == 429 || status == 403;
    let limited = status == 429 || wait.is_some() || left.as_deref().map(str::trim) == Some("0");
    (refused && limited).then_some(wait)
}

/// The answer `gh api --include` printed: the status, the headers, an empty
/// line and the body.
fn read_included(printed: &str) -> Option<Answer> {
    let printed = printed.replace("\r\n", "\n");
    let (head, body) = printed.split_once("\n\n").unwrap_or((&printed, ""));
    let mut lines = head.lines();
    let first = lines.next().filter(|line| line.starts_with("HTTP/"))?;
    let status = first.split_whitespace().nth(1)?.parse().ok()?;
    let headers: Vec<_> = lines.filter_map(|line| line.split_once(':')).collect();
    let header = |name: &str| {
        let found = headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name));
        found.map(|(_, value)| value.trim().to_string())
    };
    let limited = limit_in(
        status,
        header("retry-after"),
        header("x-ratelimit-remaining"),
    );
    Some(Answer {
        status,
        limited,
        body: serde_json::from_str(body).unwrap_or_default(),
    })
}

/// Send `message` with Forager's sign-in, if that is still the account Review
/// named.
pub async fn send(outbox: &Outbox, message: Message) -> Outcome {
    match account().await {
        Account::SignedIn { login } if login.eq_ignore_ascii_case(&message.account) => {
            outbox.send(&GitHub::signed_in().await, message).await
        }
        Account::SignedIn { .. } => not_sent(
            "Forager is now signed in to GitHub with another account. Look at the report again.",
        ),
        _ => not_sent("GitHub did not confirm Forager's sign-in."),
    }
}

/// Sends reports, one at a time, and knows what came of the last one.
#[derive(Default)]
pub struct Outbox {
    last: tokio::sync::Mutex<Option<(Message, Outcome)>>,
}

impl Outbox {
    /// Send `message`, unless it was sent before. When no answer came the last
    /// time, that report is looked for first, and as long as the issues cannot
    /// be read nothing is sent.
    pub async fn send(&self, github: &GitHub, message: Message) -> Outcome {
        let Ok(mut last) = self.last.try_lock() else {
            return Outcome::Sending;
        };
        if let Some((earlier, Outcome::Sent { .. })) = &*last {
            if *earlier == message {
                return last
                    .as_ref()
                    .map(|last| last.1.clone())
                    .unwrap_or(Outcome::Sending);
            }
        }
        if let Some((earlier, Outcome::Uncertain { .. })) = &*last {
            let outcome = match github.find(earlier).await {
                Ok(None) => None,
                // The issue found answers only the same report: another one
                // is sent, as the earlier one is on GitHub.
                Ok(Some(found)) => (*earlier == message).then_some(found),
                Err(()) => Some(Outcome::Uncertain { looked: false }),
            };
            if let Some(outcome) = outcome {
                let earlier = earlier.clone();
                *last = Some((earlier, outcome.clone()));
                return outcome;
            }
        }
        let outcome = if message.title.trim().is_empty() {
            not_sent("The report has no title.")
        } else if message.text.chars().count() > MOST_CHARACTERS {
            not_sent(format!(
                "The report is longer than the {MOST_CHARACTERS} characters GitHub takes."
            ))
        } else {
            github.create(&message).await
        };
        *last = Some((message, outcome));
        if matches!(&*last, Some((_, Outcome::Uncertain { .. }))) {
            tokio::time::sleep(github.patience).await;
        }
        Self::look(github, &mut last).await
    }

    /// Look again for a report whose answer never came.
    pub async fn look_again(&self, github: &GitHub) -> Outcome {
        match self.last.try_lock() {
            Ok(mut last) => Self::look(github, &mut last).await,
            Err(_) => Outcome::Sending,
        }
    }

    async fn look(github: &GitHub, last: &mut Option<(Message, Outcome)>) -> Outcome {
        let Some((message, outcome)) = last else {
            return not_sent("Nothing was sent.");
        };
        if matches!(outcome, Outcome::Uncertain { .. }) {
            *outcome = match github.find(message).await {
                Ok(Some(found)) => found,
                Ok(None) => Outcome::Uncertain { looked: true },
                Err(()) => Outcome::Uncertain { looked: false },
            };
        }
        outcome.clone()
    }

    /// What came of the last report, for a page that opens after it was sent.
    pub fn last(&self) -> Option<Outcome> {
        match self.last.try_lock() {
            Ok(last) => last.as_ref().map(|last| last.1.clone()),
            Err(_) => Some(Outcome::Sending),
        }
    }

    /// Forget a report that is done with. One that may be on GitHub stays, so
    /// that the next is not a second copy of it.
    pub fn forget(&self) {
        if let Ok(mut last) = self.last.try_lock() {
            if !matches!(&*last, Some((_, Outcome::Uncertain { .. }))) {
                *last = None;
            }
        }
    }
}

/// GitHub's page for a new issue with the report filled in, and whether the
/// text fitted into the address. When it did not, the page asks for it.
pub fn new_issue_page(title: &str, text: &str) -> (String, bool) {
    let page = |body: &str| {
        let filled = reqwest::Url::parse_with_params(NEW_ISSUE, [("title", title), ("body", body)]);
        filled.map_or_else(|_| NEW_ISSUE.to_string(), String::from)
    };
    let whole = page(text);
    if whole.len() <= MOST_IN_ADDRESS {
        return (whole, true);
    }
    let design = text
        .starts_with("**Design request.")
        .then(|| text.lines().next())
        .flatten();
    let ask = "(Paste the report here. Forager has copied it.)";
    (
        page(&format!("{}\n\n{ask}", design.unwrap_or("")).trim_start()),
        false,
    )
}
