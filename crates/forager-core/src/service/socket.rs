//! Unix socket communication with token authentication.

use crate::protocol::{
    AuthToken, Command, CommandExt, Event, EventExt, PROTOCOL_VERSION, version_mismatch_event,
    versions_compatible,
};
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::fs;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tracing::{debug, error, info, warn};

use crate::logging::QuietRepeats;
use crate::service::Shared;
use std::sync::Arc;

/// Socket configuration.
#[derive(Debug, Clone)]
pub struct SocketConfig {
    socket_path: PathBuf,
    token_path: PathBuf,
    lock_path: PathBuf,
    auth_token: AuthToken,
}

impl SocketConfig {
    /// Create a socket configuration in `$XDG_RUNTIME_DIR/forager`.
    pub fn new(auth_token: AuthToken) -> Result<Self> {
        Ok(Self::in_dir(&default_dir(), auth_token))
    }

    /// Create a socket configuration whose files live in `dir`.
    pub fn in_dir(dir: &Path, auth_token: AuthToken) -> Self {
        Self {
            socket_path: dir.join("socket"),
            token_path: dir.join("token"),
            lock_path: dir.join("lock"),
            auth_token,
        }
    }

    pub fn socket_path(&self) -> &PathBuf {
        &self.socket_path
    }

    pub fn token_path(&self) -> &PathBuf {
        &self.token_path
    }

    pub fn auth_token(&self) -> &AuthToken {
        &self.auth_token
    }

    /// Ensure the socket directory exists with correct permissions (0700).
    pub async fn ensure_dir(&self) -> Result<()> {
        let dir = self.socket_path.parent().unwrap();
        fs::create_dir_all(dir)
            .await
            .context("Failed to create socket directory")?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = fs::metadata(dir).await?.permissions();
            perms.set_mode(0o700);
            fs::set_permissions(dir, perms).await?;
        }

        Ok(())
    }

    /// Write the auth token to the token file (0600). The file is written
    /// beside the real one and renamed over it, so a reader never sees a
    /// partly written token.
    pub async fn write_token(&self) -> Result<()> {
        let tmp_path = self.token_path.with_extension("tmp");
        let _ = fs::remove_file(&tmp_path).await;

        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&tmp_path)
                .context("Failed to write token file")?;
            std::io::Write::write_all(&mut file, self.auth_token.to_string().as_bytes())
                .context("Failed to write token file")?;
        }

        fs::rename(&tmp_path, &self.token_path)
            .await
            .context("Failed to write token file")?;
        Ok(())
    }

    /// Clean up socket and token files.
    pub async fn cleanup(&self) -> Result<()> {
        let _ = fs::remove_file(&self.socket_path).await;
        let _ = fs::remove_file(&self.token_path).await;
        Ok(())
    }
}

/// `$XDG_RUNTIME_DIR/forager`, or `/run/user/<uid>/forager` without it.
pub fn default_dir() -> PathBuf {
    let runtime_dir = std::env::var("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            let uid = unsafe { libc::getuid() };
            PathBuf::from(format!("/run/user/{}", uid))
        });
    runtime_dir.join("forager")
}

/// Another service already owns the socket.
#[derive(Debug, thiserror::Error)]
#[error("another Forager service is already running")]
pub struct AlreadyRunning;

/// Service socket for accepting client connections.
pub struct ServiceSocket {
    config: SocketConfig,
    listener: UnixListener,
    /// Held for as long as this service owns the socket. Its lock is what
    /// keeps a second service from taking the socket away.
    _lock: std::fs::File,
}

impl ServiceSocket {
    /// Create and bind the service socket. Fails with [`AlreadyRunning`],
    /// touching nothing, when another service owns it.
    pub async fn new(config: SocketConfig) -> Result<Self> {
        config.ensure_dir().await?;
        let lock = take_lock(&config.lock_path)?;

        // The lock is ours, so any socket or token left here belongs to a
        // service that has exited.
        config.cleanup().await?;
        config.write_token().await?;

        let listener =
            UnixListener::bind(&config.socket_path).context("Failed to bind Unix socket")?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = fs::metadata(&config.socket_path).await?.permissions();
            perms.set_mode(0o700);
            fs::set_permissions(&config.socket_path, perms).await?;
        }

        Ok(Self {
            config,
            listener,
            _lock: lock,
        })
    }

    pub fn config(&self) -> &SocketConfig {
        &self.config
    }

    /// Accept the next client connection.
    pub async fn accept(&self) -> std::io::Result<UnixStream> {
        self.listener.accept().await.map(|(stream, _)| stream)
    }
}

/// Take an exclusive, non-blocking lock on `path`. The kernel drops it when
/// the process exits, so a crashed service never leaves it behind.
fn take_lock(path: &Path) -> Result<std::fs::File> {
    use std::os::unix::io::AsRawFd;

    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .context("Failed to open service lock file")?;
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc != 0 {
        let err = std::io::Error::last_os_error();
        if err.kind() == std::io::ErrorKind::WouldBlock {
            return Err(AlreadyRunning.into());
        }
        return Err(err).context("Failed to lock service lock file");
    }
    Ok(file)
}

/// Wait until no service owns the socket in `config`, so a new one can be
/// started. The lock is what keeps a second service from taking the socket
/// away, and the kernel drops it when the owning process exits, so this
/// waits for the socket to be free rather than for any process to end.
pub async fn wait_until_free(config: &SocketConfig, limit: Duration) -> bool {
    let deadline = tokio::time::Instant::now() + limit;
    loop {
        match take_lock(&config.lock_path) {
            // Held only for the check: dropping it at once leaves the
            // socket free for the next service.
            Ok(lock) => {
                drop(lock);
                return true;
            }
            Err(e) if e.is::<AlreadyRunning>() => {}
            Err(_) => return false,
        }
        if tokio::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// What the kernel reports about the process on the other end of
/// `stream`: its process id and the user it runs as. Neither can be
/// claimed by another process. The process id is 0 when the peer runs in
/// another pid namespace, as between two Flatpak sandboxes, and the read
/// fails when the socket shows nothing.
pub(crate) fn peer_credentials(stream: &UnixStream) -> Option<(i32, u32)> {
    use std::os::unix::io::AsRawFd;

    let mut cred = libc::ucred { pid: 0, uid: 0, gid: 0 };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    let read = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            &mut cred as *mut libc::ucred as *mut libc::c_void,
            &mut len,
        )
    };
    (read == 0).then_some((cred.pid, cred.uid))
}

/// Authenticate a client, send its terminal replies directly and stream
/// state changes independently of those replies.
pub async fn handle_client(
    stream: UnixStream,
    auth_token: AuthToken,
    service: Arc<Shared>,
) -> Result<()> {
    let (rd, mut wr) = stream.into_split();
    // `next_line` is cancel safe, which the `select!` below needs.
    let mut lines = BufReader::new(rd).lines();

    // First message must be Hello with valid token
    let Some(line) = lines.next_line().await? else {
        return Ok(());
    };

    let hello: Command = match Command::from_line(&line) {
        Ok(cmd) => cmd,
        Err(e) => {
            send(
                &mut wr,
                &error_event("invalid_hello", &format!("Invalid hello message: {}", e)),
            )
            .await?;
            return Ok(());
        }
    };

    let (version, token) = match hello {
        Command::Hello { version, token } => (version, token),
        _ => {
            send(
                &mut wr,
                &error_event("expected_hello", "First message must be hello"),
            )
            .await?;
            return Ok(());
        }
    };

    if !versions_compatible(version, PROTOCOL_VERSION) {
        // A window newer than this service cannot talk to it, but it can
        // replace it. Only a window that proves it knows the token may
        // retire the service: hand the task back first, so the relay does
        // not keep running without supervision, and answer only once that
        // is done, so the new window waits through the hand-back instead
        // of deciding the service is stuck. Then let go of the socket, so
        // the new window's own service can take it.
        let takeover = version > PROTOCOL_VERSION && auth_token.verify(&token);
        if takeover {
            service.hand_back_for_takeover().await;
        }
        send(&mut wr, &version_mismatch_event(version)).await?;
        if takeover {
            service.stop();
        }
        return Ok(());
    }

    if !auth_token.verify(&token) {
        send(
            &mut wr,
            &error_event("auth_failed", "Invalid authentication token"),
        )
        .await?;
        return Ok(());
    }

    // The first command counts as asked for now: a window that has to look
    // something up before it can send it connects first.
    let mut first = Some(service.next_number());
    let (state, mut events) = service.observe().await;
    // Which build answers is for `client::other_build`, and not part of the
    // state a window shows.
    let mut answer = serde_json::to_value(Event::Reply(state))?;
    answer["build"] = crate::version::build_id().into();
    wr.write_all(format!("{answer}\n").as_bytes()).await?;

    loop {
        tokio::select! {
            read = lines.next_line() => {
                let Some(line) = read? else {
                    break;
                };
                let reply = match Command::from_line(&line) {
                    Ok(Command::Hello { .. }) => {
                        error_event("unexpected_hello", "The connection is already authenticated")
                    }
                    Ok(cmd) => {
                        let cmd = cmd.into();
                        let asked = first.take().unwrap_or_else(|| service.next_number());
                        // A window that goes away while its command waits for
                        // the startup work takes the command with it.
                        let turn = tokio::select! {
                            biased;
                            () = gone(&mut lines), if service.waits_for_startup(&cmd) => break,
                            turn = service.turn_after_startup(&cmd, asked) => turn,
                        };
                        match turn {
                            Ok(turn) => service.handle_in_turn(cmd, turn).await,
                            Err(refusal) => refusal,
                        }
                    }
                    Err(e) => error_event("parse_error", &format!("Failed to parse command: {e}")),
                };
                send(&mut wr, &reply).await?;
            }
            received = events.recv() => {
                match received {
                    Ok(event) => {
                        send(&mut wr, &event).await?;
                        if event == Event::Exiting {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        // Missed some changes: the current state covers them.
                        let (state, receiver) = service.observe().await;
                        events = receiver;
                        send(&mut wr, &Event::State(state)).await?;
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        }
    }

    Ok(())
}

/// Wait until the client closes its side. A further line it sends stays in the
/// buffer.
async fn gone(lines: &mut tokio::io::Lines<BufReader<tokio::net::unix::OwnedReadHalf>>) {
    if let Ok([_, ..]) = lines.get_mut().fill_buf().await {
        std::future::pending().await
    }
}

/// How long the listener waits after a failed accept before trying again,
/// so a persistent error cannot spin the loop. What a run of failures logs
/// is bounded by [`ACCEPT_LOG_QUIET`], below.
const ACCEPT_RETRY_DELAY: Duration = Duration::from_millis(100);

/// How long the accept loop stays quiet between lines about a failure it
/// keeps retrying: the first line names the failure, a line a minute later
/// says it is still there, and the retries between leave the log — the
/// last of which a contributor's report carries — room for the story
/// around the failure.
const ACCEPT_LOG_QUIET: Duration = Duration::from_secs(60);

/// Accept clients until `shutdown_rx` fires.
pub async fn run_listener(
    socket: ServiceSocket,
    service: Arc<Shared>,
    shutdown_rx: tokio::sync::broadcast::Receiver<()>,
) -> Result<()> {
    let config = socket.config().clone();
    let socket = Arc::new(socket);
    accept_clients(config, service, shutdown_rx, move || {
        let socket = socket.clone();
        async move { socket.accept().await }
    })
    .await
}

/// The listener loop behind [`run_listener`], taking one accept as a
/// function so a test can simulate an accept error. A failed accept does
/// not end the loop: `accept` can fail for passing reasons (`EMFILE`,
/// `ECONNABORTED`), and a listener that returned would leave the service
/// running and its relay supervised with nobody able to reach the socket.
/// So the error is logged and, after a brief wait, the next client is
/// accepted. What is logged is bounded: a persistent failure says one line
/// for the first of a run and one a minute after, with the run's count
/// said when an accept works again, so the log a contributor's report
/// carries keeps room for the story around the failure. Shutdown stays
/// answered throughout, through the `select!`.
pub(crate) async fn accept_clients<A, F>(
    config: SocketConfig,
    service: Arc<Shared>,
    mut shutdown_rx: tokio::sync::broadcast::Receiver<()>,
    mut accept: A,
) -> Result<()>
where
    A: FnMut() -> F,
    F: std::future::Future<Output = std::io::Result<UnixStream>>,
{
    let mut quiet = QuietRepeats::new(ACCEPT_LOG_QUIET);
    loop {
        tokio::select! {
            _ = shutdown_rx.recv() => {
                info!("Socket listener shutdown requested");
                break;
            }
            accepted = accept() => {
                match accepted {
                    Ok(stream) => {
                        if let Some(held) = quiet.run_ends() {
                            info!("Socket accepts work again; {held} failures were held quiet");
                        }
                        let token = config.auth_token().clone();
                        let service = service.clone();
                        tokio::spawn(async move {
                            if let Err(e) = handle_client(stream, token, service).await {
                                if client_went_away(&e) {
                                    debug!("Client went away: {}", e);
                                } else {
                                    warn!("Client handler error: {}", e);
                                }
                            }
                        });
                    }
                    Err(e) => {
                        if let Some(line) = quiet.failure(&format!("Socket accept error: {e}")) {
                            error!("{line}");
                        }
                        tokio::time::sleep(ACCEPT_RETRY_DELAY).await;
                    }
                }
            }
        }
    }
    config.cleanup().await
}

/// Whether a connection ended because the client closed its side. A window
/// opens one for each command and closes it once it has the reply, often
/// before it has taken the state change that follows.
fn client_went_away(error: &anyhow::Error) -> bool {
    use std::io::ErrorKind::{BrokenPipe, ConnectionReset, UnexpectedEof};
    let kind = error.downcast_ref::<std::io::Error>().map(|e| e.kind());
    matches!(kind, Some(BrokenPipe | ConnectionReset | UnexpectedEof))
}

fn error_event(code: &str, message: &str) -> Event {
    Event::Error {
        code: code.to_string(),
        text: message.to_string(),
    }
}

/// Write one event line.
async fn send<W: tokio::io::AsyncWrite + Unpin>(wr: &mut W, event: &Event) -> Result<()> {
    wr.write_all(event.to_line()?.as_bytes()).await?;
    wr.flush().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[tokio::test]
    async fn socket_config_creation() {
        let token = AuthToken::new();
        let config = SocketConfig::new(token).unwrap();

        assert!(config.socket_path().ends_with("forager/socket"));
        assert!(config.token_path().ends_with("forager/token"));
    }

    #[tokio::test]
    async fn socket_dir_permissions() {
        // Built in a temporary directory so the test does not change
        // XDG_RUNTIME_DIR for the tests running beside it.
        let dir = tempdir().unwrap();
        let config = SocketConfig::in_dir(&dir.path().join("forager"), AuthToken::new());
        config.ensure_dir().await.unwrap();

        let metadata = fs::metadata(config.socket_path().parent().unwrap())
            .await
            .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            assert_eq!(metadata.mode() & 0o777, 0o700);
        }
    }

    #[tokio::test]
    async fn token_file_is_private() {
        let dir = tempdir().unwrap();
        let config = SocketConfig::in_dir(dir.path(), AuthToken::new());
        config.write_token().await.unwrap();

        let metadata = fs::metadata(config.token_path()).await.unwrap();
        use std::os::unix::fs::MetadataExt;
        assert_eq!(metadata.mode() & 0o777, 0o600);
        let written = fs::read_to_string(config.token_path()).await.unwrap();
        assert_eq!(written, config.auth_token().to_string());
    }

    #[tokio::test]
    async fn waiting_for_a_free_socket_waits_for_its_owner() {
        let dir = tempdir().unwrap();
        let config = SocketConfig::in_dir(dir.path(), AuthToken::new());

        // A service owns the socket: the wait must give up on it.
        let owner = take_lock(&config.lock_path).unwrap();
        assert!(!wait_until_free(&config, Duration::from_millis(200)).await);
        drop(owner);

        // With no owner, the wait returns at once.
        assert!(wait_until_free(&config, Duration::from_secs(1)).await);
    }
}
