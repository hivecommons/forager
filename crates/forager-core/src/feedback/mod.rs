//! Reports a contributor sends from the Feedback page to Forager's public
//! issue list. What is private is taken out here ([`remove`]), before the page
//! or GitHub has the text; [`collect`] gets the diagnostics and [`github`]
//! sends the report.

pub mod collect;
pub mod facts;
pub mod github;
pub mod remove;
#[cfg(test)]
mod fix_tests;
#[cfg(test)]
mod tests;

use facts::Facts;
use remove::Removal;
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
pub fn report(draft: &Draft, facts: Option<Facts>) -> String {
    let (kind, first, second) = match draft.kind {
        Kind::Problem => ("A problem.", "What happened", "What I expected"),
        Kind::Idea => ("An idea.", "What I would like", "What it would help me do"),
        Kind::Design => (
            // Searched for on GitHub: keep the words.
            "Design request. Needs an approved mock-up before any code.",
            "What is hard to see, find or use",
            "What I would like instead",
        ),
    };
    let mut text = format!("**{kind}**\n");
    if draft.kind == Kind::Design {
        text += &format!("\n## Page\n{}\n", remove::fact(&draft.page));
    }
    for (question, answer) in [(first, &draft.first), (second, &draft.second)] {
        let answer = remove::typed(answer);
        let answer = Some(answer.trim()).filter(|answer| !answer.is_empty());
        text += &format!("\n## {question}\n{}\n", answer.unwrap_or("(no answer)"));
    }
    let end = "\nSent from Forager\n";
    if let Some(facts) = facts {
        let room = MOST_AT_FIRST.saturating_sub(text.chars().count() + end.len());
        text += &diagnostics(facts, draft.names, room);
    }
    text + end
}

/// The diagnostics, in at most `room` characters: the oldest lines of the log
/// go first, and the report says how many did.
fn diagnostics(facts: Facts, names: bool, room: usize) -> String {
    let log = facts.log;
    let mut removal = Removal::new(facts.private, names);
    for entry in &log {
        removal.learn(&entry.text);
    }
    let mut text = String::from("\n## Diagnostics\n");
    for fact in &facts.system {
        text += &format!("- {}\n", remove::fact(&removal.text(fact)));
    }
    match &facts.relays {
        None => text += "- The background service did not answer\n",
        Some(relays) if relays.is_empty() => text += "- No relay runs\n",
        Some(relays) => {
            for relay in relays {
                let name = remove::fact(&removal.name(&relay.name));
                let doing = remove::fact(&removal.text(&relay.doing));
                text += &format!("- {name}: {doing}\n");
            }
        }
    }
    let lines: Vec<String> = log
        .iter()
        .map(|entry| {
            let line: String = removal.text(&entry.text).replace('\n', " ");
            let short: String = line.chars().take(400).collect();
            let cut = if short.len() < line.len() { " …" } else { "" };
            let left_out = match entry.more {
                0 => String::new(),
                more => format!(" [{more} more lines of output left out]"),
            };
            format!("{} {}{cut}{left_out}\n", entry.head, short.trim_end())
        })
        .collect();
    if lines.is_empty() {
        return text + "\nForager's log has no lines.\n";
    }
    // Longer than any run of backticks in the log, which would end it.
    let ticks = lines
        .iter()
        .flat_map(|line| line.split(|c| c != '`'))
        .map(str::len)
        .max();
    let fence = "`".repeat(ticks.unwrap_or(0).max(2) + 1);
    let note = "\nThe last 000 lines of Forager's log (times in UTC). 000 older ones were left out to fit.\n";
    let mut room = room.saturating_sub(text.chars().count() + note.len() + 2 * fence.len() + 8);
    let fitting = lines.iter().rev().take_while(|line| {
        let fits = line.chars().count() <= room;
        room = room.saturating_sub(line.chars().count());
        fits
    });
    let kept = fitting.count();
    let dropped = match lines.len() - kept {
        0 => String::new(),
        dropped => format!(" {dropped} older ones were left out to fit."),
    };
    text += &format!("\nThe last {kept} lines of Forager's log (times in UTC).{dropped}\n");
    text + &format!(
        "{fence}text\n{}{fence}\n",
        lines[lines.len() - kept..].concat()
    )
}
