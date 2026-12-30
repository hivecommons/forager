//! Connections from this user only.
//!
//! The server listens on `127.0.0.1`, so nothing on another computer reaches
//! it, but every user of this computer could. The kernel knows which user
//! owns the other end of a connection on this computer: Linux lists every
//! TCP socket with its owner in `/proc/net/tcp`. A connection whose other end
//! is not this user's, or whose owner cannot be found, is closed before a
//! byte of it is read.

use std::future::Future;
use std::net::SocketAddr;
use std::time::Duration;

use forager_core::logging::QuietRepeats;

/// The owner of the socket that is at `local` and connected to `remote`, in
/// the text of `/proc/net/tcp`. Only IPv4 sockets are listed there, which is
/// all a server on `127.0.0.1` sees.
pub fn owner_in(table: &str, local: SocketAddr, remote: SocketAddr) -> Option<u32> {
    let (SocketAddr::V4(local), SocketAddr::V4(remote)) = (local, remote) else {
        return None;
    };
    let address = |a: std::net::SocketAddrV4| {
        // The kernel writes the address as one number in this computer's byte
        // order, and the port in hexadecimal.
        format!(
            "{:08X}:{:04X}",
            u32::from_ne_bytes(a.ip().octets()),
            a.port()
        )
    };
    let (local, remote) = (address(local), address(remote));
    table.lines().skip(1).find_map(|line| {
        let fields: Vec<&str> = line.split_whitespace().collect();
        // sl local_address rem_address st tx:rx tr:when retrnsmt uid ...
        (fields.len() > 7 && fields[1] == local && fields[2] == remote)
            .then(|| fields[7].parse().ok())
            .flatten()
    })
}

/// Whether the other end of the connection from `peer` to this server at
/// `server` belongs to this user. From the client's side, its socket is at
/// `peer` and connected to `server`.
pub fn is_own(server: SocketAddr, peer: SocketAddr) -> bool {
    let Ok(table) = std::fs::read_to_string("/proc/net/tcp") else {
        return false;
    };
    owner_in(&table, peer, server) == Some(unsafe { libc::getuid() })
}

/// How long the listener waits after a failed accept before trying again,
/// so a persistent error cannot spin the loop. What a run of failures logs
/// is bounded by [`LOG_QUIET`], below.
const ACCEPT_RETRY_DELAY: Duration = Duration::from_millis(100);

/// How long the accept loop stays quiet between lines about connections it
/// refuses or cannot accept: another user of this computer chooses how
/// often to knock, and the log — the last of which a contributor's report
/// carries — is bounded here, not by their patience.
const LOG_QUIET: Duration = Duration::from_secs(60);

/// What one raw accept gives: the connection taken and the address of its
/// other end, or the error that stopped one being taken.
type Accepted = std::io::Result<(tokio::net::TcpStream, SocketAddr)>;

/// One raw accept, as a trait so the accept loop below can be run against
/// a make-believe listener in a test.
trait RawAccept {
    fn raw_accept(&mut self) -> impl Future<Output = Accepted>;
}

impl RawAccept for tokio::net::TcpListener {
    fn raw_accept(&mut self) -> impl Future<Output = Accepted> {
        self.accept()
    }
}

/// A listener that hands on only the connections of this user.
pub struct OwnUser(pub tokio::net::TcpListener);

impl axum::serve::Listener for OwnUser {
    type Io = tokio::net::TcpStream;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        accept_from(&mut self.0).await
    }

    fn local_addr(&self) -> std::io::Result<Self::Addr> {
        self.0.local_addr()
    }
}

/// The accept loop behind `OwnUser`'s `accept`: hand on one connection of
/// this user's own, keeping the log bounded while it refuses the rest. A
/// connection of another user of this computer is closed before a byte of
/// it is read, and the refusals say one line for the first of a run —
/// their rate is chosen by whoever is knocking — and one a minute after,
/// with the run's count said when a connection of this user's own ends it.
/// A failed accept waits, as axum's own listener does, and its failures
/// are bounded the same way.
async fn accept_from(raw: &mut impl RawAccept) -> (tokio::net::TcpStream, SocketAddr) {
    let mut refused = QuietRepeats::new(LOG_QUIET);
    let mut failed = QuietRepeats::new(LOG_QUIET);
    loop {
        match raw.raw_accept().await {
            Ok((stream, peer)) => {
                let Ok(server) = stream.local_addr() else {
                    continue;
                };
                if is_own(server, peer) {
                    if let Some(held) = refused.run_ends() {
                        tracing::info!(
                            "A connection of this user's own is accepted again; {held} refusals held quiet"
                        );
                    }
                    if let Some(held) = failed.run_ends() {
                        tracing::info!(
                            "Connections are accepted again; {held} failures held quiet"
                        );
                    }
                    return (stream, peer);
                }
                if let Some(line) =
                    refused.failure("Refused a connection from another user of this computer")
                {
                    tracing::warn!("{line}");
                }
            }
            Err(e) => {
                // Out of file descriptors, most likely: wait, as axum's
                // own listener does.
                if let Some(line) = failed.failure(&format!("Cannot accept a connection: {e}")) {
                    tracing::warn!("{line}");
                }
                tokio::time::sleep(ACCEPT_RETRY_DELAY).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    fn addr(s: &str) -> SocketAddr {
        s.parse().unwrap()
    }

    #[test]
    fn the_owner_of_a_connection_is_found_in_the_table() {
        // 127.0.0.1 is 0100007F on a little-endian computer.
        let ip = format!("{:08X}", u32::from_ne_bytes([127, 0, 0, 1]));
        let table = format!(
            "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n\
             0: {ip}:B7D9 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 1 1\n\
             1: {ip}:D431 {ip}:B7D9 01 00000000:00000000 00:00000000 00000000  1001        0 2 1\n\
             2: {ip}:B7D9 {ip}:D431 01 00000000:00000000 00:00000000 00000000  1000        0 3 1\n"
        );
        // 0xB7D9 = 47065, 0xD431 = 54321.
        let server = addr("127.0.0.1:47065");
        let peer = addr("127.0.0.1:54321");
        assert_eq!(owner_in(&table, peer, server), Some(1001));
        assert_eq!(owner_in(&table, addr("127.0.0.1:1"), server), None);
    }

    #[tokio::test]
    async fn a_connection_of_this_user_is_own_and_others_are_not_found() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server = listener.local_addr().unwrap();
        let client = tokio::net::TcpStream::connect(server).await.unwrap();
        let (_accepted, peer) = listener.accept().await.unwrap();
        assert_eq!(peer, client.local_addr().unwrap());
        assert!(is_own(server, peer));
        // A connection the table does not have is not taken for this user's.
        assert!(!is_own(server, addr("127.0.0.1:1")));
    }

    /// A writer the subscriber below is pointed at, so the lines the
    /// accept loop logs land somewhere a test can read.
    #[derive(Clone)]
    struct Sink(Arc<Mutex<Vec<u8>>>);

    impl std::io::Write for Sink {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// What this thread logs from now on, as text. `set_default` serves
    /// this thread only — a `#[tokio::test]` runs on its own thread — so
    /// tests running beside each other keep their lines apart. The guard
    /// is kept for the thread's life, which ends with the test.
    fn captured() -> Arc<Mutex<Vec<u8>>> {
        let logged = Arc::new(Mutex::new(Vec::new()));
        let buffer = logged.clone();
        std::mem::forget(tracing::subscriber::set_default(
            tracing_subscriber::fmt()
                .with_ansi(false)
                .with_max_level(tracing::Level::INFO)
                .with_writer(move || Sink(buffer.clone()))
                .finish(),
        ));
        logged
    }

    /// What one make-believe accept does: fail, or hand on a connection
    /// whose peer address is reported as another user's (`Refuse`) or as
    /// this user's own (`Own`).
    enum Step {
        Fail,
        Refuse,
        Own,
    }

    /// A make-believe listener, so the accept loop can be run against
    /// refusals and errors a test chooses. Its connections are real, for
    /// `is_own` reads them out of `/proc/net/tcp`, but their peer
    /// addresses are what the step says they are.
    struct Fake {
        listener: tokio::net::TcpListener,
        steps: Vec<Step>,
    }

    impl RawAccept for Fake {
        fn raw_accept(&mut self) -> impl Future<Output = Accepted> {
            async move {
                match self.steps.remove(0) {
                    Step::Fail => Err(std::io::Error::new(
                        std::io::ErrorKind::ConnectionAborted,
                        "simulated aborted connection",
                    )),
                    // A peer address the table does not have is not this
                    // user's, which is how a refusal is made to happen.
                    Step::Refuse => Ok(self
                        .listener
                        .accept()
                        .await
                        .map(|(stream, _)| (stream, addr("127.0.0.1:1")))?),
                    Step::Own => self.listener.accept().await,
                }
            }
        }
    }

    /// A run of refusals and accept failures says one line each, not one a
    /// knock or a retry: another user of this computer chooses how often
    /// to knock, and the log is what a contributor's report carries. The
    /// run's count is said once, when a connection of this user's own ends
    /// it.
    #[tokio::test]
    async fn refusals_and_failures_log_one_line_then_the_count() {
        let logged = captured();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server = listener.local_addr().unwrap();

        // The connections the steps hand on, made first so a step's accept
        // finds them waiting, and held so their sockets stay in the table
        // for `is_own` to find.
        let mut _held = Vec::new();
        for _ in 0..3 {
            _held.push(tokio::net::TcpStream::connect(server).await.unwrap());
        }
        let mut fake = Fake {
            listener,
            steps: vec![Step::Fail, Step::Fail, Step::Refuse, Step::Refuse, Step::Own],
        };

        let (_stream, peer) = accept_from(&mut fake).await;
        assert!(is_own(server, peer), "the own connection is handed on");

        let logged = String::from_utf8(std::mem::take(&mut *logged.lock().unwrap())).unwrap();
        let said: Vec<&str> = logged
            .lines()
            .filter(|line| {
                line.contains("Cannot accept") || line.contains("Refused") || line.contains("again")
            })
            .collect();
        assert_eq!(said.len(), 4, "the lines said, was: {logged}");
        assert!(
            said[0].contains("WARN") && said[0].contains("Cannot accept a connection"),
            "one line for the first failure, was: {said:?}"
        );
        assert!(
            said[1].contains("WARN") && said[1].contains("Refused a connection"),
            "one line for the first refusal, was: {said:?}"
        );
        assert!(
            said[2].contains("INFO") && said[2].contains("1 refusals held quiet"),
            "the refusals' count, was: {said:?}"
        );
        assert!(
            said[3].contains("INFO") && said[3].contains("1 failures held quiet"),
            "the failures' count, was: {said:?}"
        );
    }
}
