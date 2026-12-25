//! What a test logs, for tests of the log. One subscriber serves the whole
//! test program and keeps each thread's lines apart, so tests that run beside
//! each other do not see each other's, and none can hide a log call from
//! another. A `#[tokio::test]` runs its tasks on its own thread; what a
//! `spawn_blocking` call logs is on another thread and is not kept.

use std::cell::RefCell;
use std::sync::Once;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Metadata, Subscriber};

thread_local! {
    static LINES: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// A subscriber that keeps every event it sees as text, level first.
struct Captured;

struct Text<'a>(&'a mut String);

impl Visit for Text<'_> {
    fn record_debug(&mut self, _: &Field, value: &dyn std::fmt::Debug) {
        self.0.push_str(&format!(" {value:?}"));
    }
}

impl Subscriber for Captured {
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }
    fn record(&self, _: &Id, _: &Record<'_>) {}
    fn record_follows_from(&self, _: &Id, _: &Id) {}
    fn event(&self, event: &Event<'_>) {
        let mut line = event.metadata().level().to_string();
        event.record(&mut Text(&mut line));
        LINES.with_borrow_mut(|lines| lines.push(line));
    }
    fn enter(&self, _: &Id) {}
    fn exit(&self, _: &Id) {}
}

/// Keep what this thread logs from now on.
pub fn start() {
    static INSTALL: Once = Once::new();
    INSTALL.call_once(|| tracing::subscriber::set_global_default(Captured).unwrap());
    LINES.with_borrow_mut(Vec::clear);
}

/// The lines since the last call that contain one of `words`.
pub fn take(words: &[&str]) -> Vec<String> {
    let mut lines = LINES.with_borrow_mut(std::mem::take);
    lines.retain(|line| words.iter().any(|word| line.contains(word)));
    lines
}
