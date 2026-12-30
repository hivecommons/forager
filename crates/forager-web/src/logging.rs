//! The tracing sink both `forager-web` processes write to, ported from the
//! window's `src-tauri/src/logging.rs`. The server process and the
//! `--service` background process are the same executable with the same
//! environment, so both resolve the same directory under the XDG state dir
//! and their events land side by side — and the service's logs go somewhere
//! at all, for its stderr is null when the server spawned it. Nothing leaves
//! the machine but the lines a contributor sends with a report from the
//! Feedback page. When the directory cannot be written — a read-only home,
//! say — logs fall back to stderr, which is where they went before this
//! module existed. A panic is logged too: the hook [`init`](init) chains
//! writes one ERROR line before the process is lost, in both processes.

use std::path::{Path, PathBuf};

use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::EnvFilter;

/// How many daily files to keep. The appender counts the file it is
/// writing and may keep one fewer than asked, so ask for one more than the
/// week of history this is meant to leave.
const MAX_LOG_FILES: usize = 8;

/// Install the process-wide tracing subscriber. Called first thing in
/// `main`, before the `--service` branch, so every later event — server
/// or service — has somewhere to go.
pub fn init() {
    let builder = tracing_subscriber::fmt().with_env_filter(
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
    );
    match file_appender() {
        // A file is read without a terminal to colour it for.
        Some(appender) => builder.with_ansi(false).with_writer(appender).init(),
        None => builder.with_writer(std::io::stderr).init(),
    }
    // After the subscriber, so the hook's event has somewhere to go.
    let previous = std::panic::take_hook();
    std::panic::set_hook(hook_chaining_to(previous));
}

/// The panic hook `init` installs: one ERROR event naming the thread,
/// place and message, then `previous` for whatever it did before — the
/// default hook's stderr report, or a test's recorder.
fn hook_chaining_to(
    previous: Box<dyn Fn(&std::panic::PanicHookInfo<'_>) + Send + Sync + 'static>,
) -> Box<dyn Fn(&std::panic::PanicHookInfo<'_>) + Send + Sync + 'static> {
    Box::new(move |info| {
        let panicking = std::thread::current();
        tracing::error!(
            target: "forager::panic",
            thread = panicking.name().unwrap_or("<unnamed>"),
            at = panic_location(info),
            "panic: {}",
            panic_message(info)
        );
        previous(info);
    })
}

/// Where the panic was raised, as `file:line:column`, or a placeholder
/// for the locations the payload does not carry.
fn panic_location(info: &std::panic::PanicHookInfo<'_>) -> String {
    info.location().map_or_else(
        || "<unknown>".to_string(),
        |location| {
            format!("{}:{}:{}", location.file(), location.line(), location.column())
        },
    )
}

/// The message of `panic!` with a format string or a literal, or a
/// placeholder for the payloads `panic_any` can yield.
fn panic_message(info: &std::panic::PanicHookInfo<'_>) -> String {
    let payload = info.payload();
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_string()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "a non-string panic payload".to_string()
    }
}

/// A daily-rotated, size-of-set-bounded appender under the XDG state dir,
/// or `None` when no appender can be made there.
fn file_appender() -> Option<RollingFileAppender> {
    appender_in(&log_dir()?)
}

/// An appender writing `forager.log.<date>` files under `dir`, making the
/// directory first, or `None` when that cannot be done.
fn appender_in(dir: &Path) -> Option<RollingFileAppender> {
    std::fs::create_dir_all(dir).ok()?;
    RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix("forager.log")
        .max_log_files(MAX_LOG_FILES)
        .build(dir)
        .ok()
}

/// `<XDG state dir>/forager`, or `None` where the platform names no state
/// dir. On Linux this is `$XDG_STATE_HOME/forager`, `~/.local/state/forager`
/// by default: the same directory the window's processes write, so a
/// contributor who sends a report from either tells the same story.
pub fn log_dir() -> Option<PathBuf> {
    dirs::state_dir().map(|dir| dir.join("forager"))
}

#[cfg(test)]
#[path = "logging_tests.rs"]
mod tests;
