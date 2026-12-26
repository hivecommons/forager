//! Reports a contributor sends from the Feedback page to Forager's public
//! issue list. What is private is taken out here ([`remove`]), before the page
//! or GitHub has the text.

pub mod facts;
pub mod remove;
#[cfg(test)]
mod tests;

use facts::Facts;
use serde::Deserialize;

/// The most characters GitHub takes in an issue.
pub const MOST_CHARACTERS: usize = 65_536;
/// The most a report starts with, which leaves the contributor room to add to
/// it.
const MOST_AT_FIRST: usize = 64_000;
/// The most lines of Forager's log a report has.
pub const LOG_LINES: usize = 200;

/// What a report is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Problem,
    Idea,
    /// An idea about how Forager looks or is laid out.
    Design,
}

/// The answers on the Feedback page.
#[derive(Debug, Clone, Deserialize)]
pub struct Draft {
    pub kind: Kind,
    /// The answers to the two questions of the kind.
    pub first: String,
    pub second: String,
    /// The page of the app a design is about.
    #[serde(default)]
    pub page: String,
    pub diagnostics: bool,
    /// Whether hives, relays and repositories keep their names.
    pub names: bool,
}

/// The text of the report, with `facts` when the contributor includes the
/// diagnostics.
pub fn report(_draft: &Draft, _facts: Option<Facts>) -> String {
    String::new()
}
