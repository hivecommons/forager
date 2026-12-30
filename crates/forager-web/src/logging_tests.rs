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
    writeln!(appender, "the tab did not answer").unwrap();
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
    assert!(logged.contains("the tab did not answer"));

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

/// A panic reaches the log as one ERROR line naming the thread, the
/// place and the message, and the hook that ran before it still runs:
/// the log line is what the service's null stderr was losing, the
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
    // The panic is raised a few lines up in this file, so the place the
    // hook logs is the one `file!` names here; in the window's logging.rs
    // the same assertion read "logging.rs", where the test lived then.
    assert!(logged.contains(file!()), "the source location, was: {logged}");
}
