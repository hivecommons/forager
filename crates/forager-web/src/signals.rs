//! The signals a Forager process takes, and the one it survives.
//!
//! Both Forager processes — the server of the pages and the background
//! service — end on Ctrl-C and SIGTERM, which quit and hand the task back
//! (#180). A terminal that closes sends SIGHUP to everything it started,
//! which neither process may take as its end: the service is the only thing
//! watching the relay, and the pages are the only way to reach it, so a
//! relay would go on taking tasks with nobody watching it. Instead the
//! process goes on without the terminal, as it does when Forager is started
//! from the app menu, where no terminal is closed; closing a tab stops
//! nothing, as the docs teach (`docs/browser.md`).
//!
//! The handlers are installed by [`watch`], before anything is waited for:
//! from there on SIGHUP no longer ends this process, also while nothing
//! polls for it.

use std::future::Future;
use tokio::signal::unix::{Signal, SignalKind};

/// The signals that can end a Forager process, and the one a closing
/// terminal sends, watched together.
pub struct Watched {
    interrupt: Option<Signal>,
    terminate: Option<Signal>,
    hangup: Option<Signal>,
}

/// Install the signal handlers of a Forager process. From the moment this
/// returns, a closing terminal (SIGHUP) no longer ends this process.
pub fn watch() -> Watched {
    let install = |kind: SignalKind| tokio::signal::unix::signal(kind).ok();
    Watched {
        interrupt: install(SignalKind::interrupt()),
        terminate: install(SignalKind::terminate()),
        hangup: install(SignalKind::hangup()),
    }
}

impl Watched {
    /// Wait for what ends this Forager process: Ctrl-C, SIGTERM, or `quit`,
    /// which says its own sentence when it ends it. A closing terminal does
    /// not end it: `closed` runs instead, once for each SIGHUP, and the wait
    /// goes on.
    pub async fn wait_for_end<Q, F>(&mut self, quit: Q, mut closed: F) -> &'static str
    where
        Q: Future<Output = &'static str>,
        F: FnMut(),
    {
        let mut quit = Box::pin(quit);
        loop {
            tokio::select! {
                said = received(&mut self.interrupt) => return said,
                said = received(&mut self.terminate) => return said,
                said = &mut quit => return said,
                // Only the terminal is gone; the wait goes on.
                _ = received(&mut self.hangup) => closed(),
            }
        }
    }
}

/// The sentence a signal that ends a Forager process ends it with, once it
/// arrives.
async fn received(signal: &mut Option<Signal>) -> &'static str {
    let signal = match signal.as_mut() {
        Some(signal) => signal,
        // The handler could not be installed; nothing arrives.
        None => std::future::pending().await,
    };
    signal.recv().await;
    "Shutdown signal received"
}

/// The terminal this process was started from is gone: take over the files
/// it gave, so nothing that still reads or writes them fails on a terminal
/// that no longer answers.
pub fn detach_from_terminal() {
    let null = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/null");
    let null = match null {
        Ok(null) => null,
        Err(e) => {
            tracing::warn!("Cannot detach from the terminal: {e}");
            return;
        }
    };
    use std::os::unix::io::AsRawFd;
    for take in [0, 1, 2] {
        // A file descriptor of the terminal's own, closed with it, becomes
        // one of `/dev/null`, which answers every read and write.
        if unsafe { libc::dup2(null.as_raw_fd(), take) } == -1 {
            tracing::warn!(
                "Cannot take over the terminal's files: {}",
                std::io::Error::last_os_error()
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    /// The signal tests send real signals to this process, so they take
    /// turns: a signal sent for one is received by whichever test waits
    /// for it.
    static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// Send this process `signal`, as a terminal's close or a Ctrl-C does.
    fn arrive(signal: i32) {
        assert_eq!(unsafe { libc::kill(libc::getpid(), signal) }, 0);
    }

    /// Waited on with nothing else that ends Forager.
    fn never() -> std::future::Pending<&'static str> {
        std::future::pending()
    }

    /// A Forager waiting for its end, with the count of terminals that
    /// closed meanwhile: the wait starts, then the moment passes for a
    /// signal to arrive, so the test says what one does to a running wait,
    /// as a terminal does.
    async fn waiting() -> (tokio::task::JoinHandle<&'static str>, Arc<AtomicU32>) {
        let closed = Arc::new(AtomicU32::new(0));
        let seen = closed.clone();
        let waiting = tokio::spawn(async move {
            let mut watched = watch();
            watched
                .wait_for_end(never(), move || {
                    seen.fetch_add(1, Ordering::Relaxed);
                })
                .await
        });
        // The watch is installed and the wait under way.
        tokio::time::sleep(Duration::from_millis(100)).await;
        (waiting, closed)
    }

    #[tokio::test]
    async fn a_closing_terminal_does_not_end_forager() {
        let _turn = TURN.lock().unwrap();
        let (waiting, closed) = waiting().await;
        arrive(libc::SIGHUP);
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(closed.load(Ordering::Relaxed), 1, "the terminal was not seen");
        assert!(!waiting.is_finished(), "SIGHUP ended Forager");
        waiting.abort();
    }

    #[tokio::test]
    async fn ctrl_c_and_sigterm_still_end_forager() {
        let _turn = TURN.lock().unwrap();
        for signal in [libc::SIGINT, libc::SIGTERM] {
            let (waiting, closed) = waiting().await;
            arrive(signal);
            let said = tokio::time::timeout(Duration::from_secs(5), waiting)
                .await
                .expect("the signal did not end Forager")
                .unwrap();
            assert_eq!(said, "Shutdown signal received", "signal {signal}");
            assert_eq!(closed.load(Ordering::Relaxed), 0);
        }
    }
}
