//! A stand-in that builds and does nothing, to see the tests fail.

use super::remove::Private;
use std::path::Path;

/// What the diagnostics are made of. None of it is fit to be shown: the
/// private parts are taken out in [`super::report`].
#[derive(Default)]
pub struct Facts {
    /// One line each: Forager, hivectl, the container programs, the system.
    pub system: Vec<String>,
    /// The relays, or `None` when the background service does not answer.
    pub relays: Option<Vec<RelayFact>>,
    pub log: Vec<Entry>,
    pub private: Private,
}

pub struct RelayFact {
    pub name: String,
    /// What it does and the code of the reason, such as `Idle (NO_WORK)`.
    pub doing: String,
}

/// One line Forager wrote to its log.
#[derive(Debug, PartialEq)]
pub struct Entry {
    /// The day, the time and the level.
    pub head: String,
    pub text: String,
    /// How many lines another program's output has after it. They can have
    /// anything in them and are not kept.
    pub more: usize,
}

pub fn read_log(_dir: &Path) -> Vec<Entry> {
    Vec::new()
}

pub(super) fn log_entries(_log: &str) -> Vec<Entry> {
    Vec::new()
}
