//! The tracing sink both Forager processes write to. The window process
//! and the `--service` background process are the same executable with the
//! same environment, so both resolve the same directory under the XDG state
//! dir and their events land side by side: a tray failure in one next to a
//! lost service connection in the other. Nothing leaves the machine. When
//! the directory cannot be written — a read-only home, say — logs fall
//! back to stderr, which is where they went before this module existed.

use std::path::{Path, PathBuf};

use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::EnvFilter;

/// How many daily files to keep. The appender counts the file it is
/// writing and may keep one fewer than asked, so ask for one more than
/// the week of history this is meant to leave.
const MAX_LOG_FILES: usize = 8;

/// Install the process-wide tracing subscriber. Called first thing in
/// `main`, before the `--service` branch, so every later event — window
/// or service — has somewhere to go.
pub fn init() {
    let builder =
        tracing_subscriber::fmt().with_env_filter(EnvFilter::new("forager=info,tauri=warn"));
    match file_appender() {
        // A file is read without a terminal to colour it for.
        Some(appender) => builder.with_ansi(false).with_writer(appender).init(),
        None => builder.with_writer(std::io::stderr).init(),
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
/// state dir is the app's own.
fn log_dir() -> Option<PathBuf> {
    dirs::state_dir().map(|dir| dir.join("forager"))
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
        let file =
            std::env::temp_dir().join(format!("forager-logging-file-{}", std::process::id()));
        std::fs::write(&file, b"not a directory").unwrap();
        assert!(appender_in(&file).is_none());
        let _ = std::fs::remove_file(&file);
    }
}
