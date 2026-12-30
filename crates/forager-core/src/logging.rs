//! The tracing sink every Forager process writes to, whatever frontend it
//! belongs to: the window process and the `--service` background process of
//! `src-tauri`, and the server and service processes of `forager-web`, are
//! started with the same environment, so all resolve the same directory
//! under the XDG state dir and their events land side by side — and a
//! service's logs go somewhere at all, for its stderr is null when its
//! frontend spawned it. Nothing leaves the machine but the lines a
//! contributor sends with a report from the Feedback page. When the
//! directory cannot be written — a read-only home, say — logs fall back to
//! stderr, which is where they went before this module existed. A panic is
//! logged too: the hook [`init`](init) chains writes one ERROR line before
//! the process is lost, in every process.
//!
//! What is each frontend's own is the filter it asks for: the window quiets
//! Tauri's own logs, the browser version follows `RUST_LOG`. Each passes
//! its [`EnvFilter`] to [`init`].

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::EnvFilter;

/// How many daily files to keep. The appender counts the file it is
/// writing and may keep one fewer than asked, so ask for one more than
/// the week of history this is meant to leave.
const MAX_LOG_FILES: usize = 8;

/// Install the process-wide tracing subscriber. Called first thing in each
/// frontend's `main`, before the `--service` branch, so every later event
/// — window, server or service — has somewhere to go.
pub fn init(filter: EnvFilter) {
    let builder = tracing_subscriber::fmt().with_env_filter(filter);
    match file_appender() {
        // A file is read without a terminal to colour it for.
        Some(appender) => builder.with_ansi(false).with_writer(appender).init(),
        None => builder.with_writer(std::io::stderr).init(),
    }
    // After the subscriber, so the hook's event has somewhere to go.
    // Without this the default hook writes to stderr only, which a
    // frontend nulls for the service it spawns: a panic in the service
    // left nothing in the log a contributor is asked to send.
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

/// The message the panic was raised with. `panic!` with a format string
/// or a literal yields a string payload; `panic_any` can yield anything,
/// which no hook can print.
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
/// by default; a Flatpak runs both processes in the sandbox, where the
/// state dir is the app's own. Every frontend's processes write the same
/// directory, so a contributor who sends a report from either tells the
/// same story.
pub fn log_dir() -> Option<PathBuf> {
    dirs::state_dir().map(|dir| dir.join("forager"))
}

/// Bounds what a retry loop logs about a failure it keeps retrying: the
/// loop's own wait keeps it from spinning, but a persistent failure — out
/// of file descriptors, say — would otherwise log every retry, ten lines a
/// second, and the log is what a contributor's report carries, so a run of
/// failures would crowd the report's window with the noise of its own
/// symptom. The first failure of a run speaks, the repeats stay quiet
/// until the message changes or the given interval passes, and the run's
/// end is a chance to say how many were held back. Only the logging is
/// bounded; the loop itself is not slowed.
pub struct QuietRepeats {
    /// How long a like failure stays quiet after the last line about it.
    interval: Duration,
    /// The message of the last line said, and when it was said.
    last: Option<(String, Instant)>,
    /// Failures held back since the last line.
    held: u32,
}

impl QuietRepeats {
    /// A gate that lets a failure speak again once `interval` has passed
    /// since the last line about it, or once the failure changes.
    pub fn new(interval: Duration) -> Self {
        Self {
            interval,
            last: None,
            held: 0,
        }
    }

    /// One more failure, `message` wording the line to log. `Some(line)`
    /// when this failure may speak — the first of a run, one whose message
    /// changed, or the first after the interval — carrying how many
    /// failures were held back since the last line; `None` when this
    /// repeat stays quiet.
    pub fn failure(&mut self, message: &str) -> Option<String> {
        let now = Instant::now();
        let speaks = match &self.last {
            None => true,
            Some((last, at)) => last != message || now.duration_since(*at) >= self.interval,
        };
        if !speaks {
            self.held += 1;
            return None;
        }
        let line = if self.held == 0 {
            message.to_string()
        } else {
            format!("{message} (and {} more held quiet)", self.held)
        };
        self.last = Some((message.to_string(), now));
        self.held = 0;
        Some(line)
    }

    /// The run of failures ended — the retry worked, or whatever was
    /// retried stopped. `Some(count)` when failures were held back without
    /// a word since the last line, so their number can be said before it
    /// is lost; the next run starts clean either way.
    pub fn run_ends(&mut self) -> Option<u32> {
        self.last = None;
        (self.held > 0).then(|| std::mem::take(&mut self.held))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The subscriber plumbing is tracing-subscriber's own; what is ours
    /// is that a writable directory gets an appender whose lines land in
    /// a forager.log.<date> file inside it.
    #[test]
    fn lines_land_in_the_rolling_file() {
        use std::io::Write;

        let dir = std::env::temp_dir().join(format!("forager-logging-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);

        let mut appender = appender_in(&dir).expect("a writable directory gets an appender");
        writeln!(appender, "the tray did not answer").unwrap();
        drop(appender);

        let mut files: Vec<_> = std::fs::read_dir(&dir)
            .expect("the appender made the directory")
            .map(|entry| entry.expect("a readable entry").path())
            .filter(|path| {
                path.file_name()
                    .is_some_and(|name| name.to_string_lossy().starts_with("forager.log."))
            })
            .collect();
        assert_eq!(files.len(), 1, "one file for one day");
        let logged = std::fs::read_to_string(&files[0]).unwrap();
        assert!(logged.contains("the tray did not answer"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Where no directory can be made there is no appender, which is where
    /// `init` falls back to stderr.
    #[test]
    fn no_appender_where_no_directory_can_be_made() {
        let file = std::env::temp_dir().join(format!("forager-logging-file-{}", std::process::id()));
        std::fs::write(&file, b"not a directory").unwrap();
        assert!(appender_in(&file).is_none());
        let _ = std::fs::remove_file(&file);
    }

    /// A run of like failures says one line, holds the repeats quiet, and
    /// gives up their count when the run ends. The loop's wait bounds its
    /// speed; this is what bounds the log's.
    #[test]
    fn a_run_of_failures_says_one_line_and_keeps_the_count() {
        let mut gate = QuietRepeats::new(Duration::from_secs(60));
        assert_eq!(
            gate.failure("Cannot accept: no more files"),
            Some("Cannot accept: no more files".into())
        );
        assert_eq!(gate.failure("Cannot accept: no more files"), None);
        assert_eq!(gate.failure("Cannot accept: no more files"), None);
        assert_eq!(gate.run_ends(), Some(2), "the repeats are counted");
        assert_eq!(gate.run_ends(), None, "the count is given up once");
        assert_eq!(
            gate.failure("Cannot accept: no more files"),
            Some("Cannot accept: no more files".into()),
            "the next run speaks afresh"
        );
    }

    /// A failure that changes, or that repeats while the interval passes,
    /// speaks again — with how many failures were held back since the last
    /// line, whichever failure they were of.
    #[test]
    fn a_changed_failure_or_a_passed_interval_speaks_again() {
        let mut gate = QuietRepeats::new(Duration::from_millis(10));
        assert_eq!(gate.failure("no more files"), Some("no more files".into()));
        assert_eq!(gate.failure("no more files"), None);
        assert_eq!(
            gate.failure("the socket is gone"),
            Some("the socket is gone (and 1 more held quiet)".into())
        );
        assert_eq!(gate.failure("the socket is gone"), None);
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(
            gate.failure("the socket is gone"),
            Some("the socket is gone (and 1 more held quiet)".into())
        );
        // Nothing was held back since the last line, so the run's end has
        // no count to give up.
        assert_eq!(gate.run_ends(), None);
    }

    /// A panic reaches the log as one ERROR line naming the thread, the
    /// place and the message, and the hook that ran before it still runs:
    /// the log line is what a service's null stderr was losing, the
    /// chained call is what a terminal or a test keeps. The hook is global
    /// process state, so the original is taken first and put back before
    /// the test ends.
    #[test]
    fn a_panic_is_logged_and_chained_to_the_previous_hook() {
        use std::io::Write;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{Arc, Mutex};

        /// A writer the subscriber under test can be pointed at, so the
        /// hook's event can be read back without touching the real log
        /// directory.
        #[derive(Clone)]
        struct Sink(Arc<Mutex<Vec<u8>>>);

        impl Write for Sink {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(buf);
                Ok(buf.len())
            }

            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }

        let logged = Arc::new(Mutex::new(Vec::new()));
        let chained_ran = Arc::new(AtomicBool::new(false));

        // `with_writer` takes a MakeWriter: for a plain Write type that
        // means a closure returning one, so each event gets a Sink handle
        // on the shared buffer.
        let buffer = logged.clone();
        let _guard = tracing::subscriber::set_default(
            tracing_subscriber::fmt()
                .with_ansi(false)
                .with_env_filter(EnvFilter::new("forager=info"))
                .with_writer(move || Sink(buffer.clone()))
                .finish(),
        );

        let previous = std::panic::take_hook();
        let recorder = chained_ran.clone();
        std::panic::set_hook(hook_chaining_to(Box::new(move |_| {
            recorder.store(true, Ordering::SeqCst);
        })));
        let _ = std::panic::catch_unwind(|| panic!("the poll task died"));
        std::panic::set_hook(previous);

        assert!(
            chained_ran.load(Ordering::SeqCst),
            "the hook chained to the one installed before it"
        );
        let logged = String::from_utf8(logged.lock().unwrap().clone()).unwrap();
        assert!(logged.contains("ERROR"), "one ERROR line, was: {logged}");
        assert!(logged.contains("panic: the poll task died"), "was: {logged}");
        assert!(
            logged.contains("a_panic_is_logged_and_chained_to_the_previous_hook"),
            "the thread name, was: {logged}"
        );
        assert!(logged.contains(file!()), "the source location, was: {logged}");
    }
}
