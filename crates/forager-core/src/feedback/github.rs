//! A stand-in that builds and does nothing, to see the tests fail.

#[cfg(test)]
mod tests;

use super::Kind;
use crate::hive::hivectl::auth::Credential;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;
use tokio::io::AsyncWriteExt;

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

impl GitHub {
    pub fn public() -> Self {
        Self {
            api: String::new(),
            credential: None,
            gh: Box::new(|| std::process::Command::new("true")),
            patience: Duration::ZERO,
            limit: Duration::ZERO,
        }
    }

    pub async fn open_issues(&self) -> Option<Vec<OpenIssue>> {
        None
    }
}

#[derive(Default)]
pub struct Outbox;

impl Outbox {
    pub async fn send(&self, _github: &GitHub, _message: Message) -> Outcome {
        Outcome::NotSent { why: String::new() }
    }

    pub async fn look_again(&self, _github: &GitHub) -> Outcome {
        Outcome::NotSent { why: String::new() }
    }

    pub fn last(&self) -> Option<Outcome> {
        None
    }

    pub fn forget(&self) {}
}

pub fn new_issue_page(_title: &str, _text: &str) -> (String, bool) {
    (String::new(), false)
}
