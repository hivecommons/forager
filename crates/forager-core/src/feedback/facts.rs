//! What the diagnostics of a report are made of, and the end of Forager's own
//! log.

use super::remove::Private;
use super::LOG_LINES;
use regex::Regex;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::LazyLock;

/// The most that is read of one log file, from its end.
const MOST_LOG_BYTES: u64 = 2 * 1024 * 1024;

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

/// The last [`LOG_LINES`] lines Forager wrote in the files of `dir`.
pub fn read_log(dir: &Path) -> Vec<Entry> {
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|file| Some(file.ok()?.path()))
        .filter(|path| {
            path.file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with("forager.log"))
        })
        .collect();
    // The names end in the day.
    files.sort();
    let mut entries = Vec::new();
    for file in files.iter().rev() {
        let mut older = log_entries(&end_of(file).unwrap_or_default());
        older.append(&mut entries);
        entries = older;
        if entries.len() >= LOG_LINES {
            break;
        }
    }
    entries.split_off(entries.len().saturating_sub(LOG_LINES))
}

fn end_of(file: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(file)?;
    let size = file.metadata()?.len();
    file.seek(SeekFrom::Start(size.saturating_sub(MOST_LOG_BYTES)))?;
    let mut bytes = Vec::new();
    file.take(MOST_LOG_BYTES).read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// The lines Forager wrote in `log`. A line without Forager's own start is the
/// rest of what another program printed.
pub(super) fn log_entries(log: &str) -> Vec<Entry> {
    static START: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"^(\d{4}-\d\d-\d\d)T(\d\d:\d\d:\d\d)\.?\d*Z\s+(ERROR|WARN|INFO|DEBUG|TRACE) (?:forager|tauri)[\w:]*: (.*)$",
        )
        .expect("a pattern")
    });
    let mut entries: Vec<Entry> = Vec::new();
    for line in log.lines() {
        if let Some(found) = START.captures(line) {
            let head = format!("{} {} {:<5}", &found[1], &found[2], &found[3]);
            entries.push(Entry {
                head,
                text: found[4].to_string(),
                more: 0,
            });
        } else if let Some(last) = entries.last_mut() {
            last.more += 1;
        }
    }
    entries
}
