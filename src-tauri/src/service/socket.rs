//! Unix socket communication with token authentication.

use crate::core::protocol::{AuthToken, Command, CommandExt, Event, EventExt, PROTOCOL_VERSION};
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use tokio::fs;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tracing::{error, info, warn};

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

        let listener = UnixListener::bind(&config.socket_path)
            .context("Failed to bind Unix socket")?;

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

/// Serve one client connection: check its hello and answer it with the
/// current state, then pass on every client's commands to the service and the
/// service's events to this client. A command's events, ending with the state
/// after it, come back through the same stream as other clients' changes, so
/// every client sees all changes in the order they were made.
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
            send(&mut wr, &error_event("invalid_hello", &format!("Invalid hello message: {}", e))).await?;
            return Ok(());
        }
    };

    let (version, token) = match hello {
        Command::Hello { version, token } => (version, token),
        _ => {
            send(&mut wr, &error_event("expected_hello", "First message must be hello")).await?;
            return Ok(());
        }
    };

    if version != PROTOCOL_VERSION {
        send(
            &mut wr,
            &error_event(
                "version_mismatch",
                &format!("Protocol version mismatch: expected {}, got {}", PROTOCOL_VERSION, version),
            ),
        )
        .await?;
        return Ok(());
    }

    if !auth_token.verify(&token) {
        send(&mut wr, &error_event("auth_failed", "Invalid authentication token")).await?;
        return Ok(());
    }

    // Subscribe before reading the state, so no change between the two is lost.
    let mut events = service.subscribe();
    send(&mut wr, &Event::State(service.current_state().await)).await?;

    loop {
        tokio::select! {
            read = lines.next_line() => {
                let Some(line) = read? else {
                    break;
                };
                match Command::from_line(&line) {
                    Ok(Command::Hello { .. }) => {
                        send(&mut wr, &Event::State(service.current_state().await)).await?;
                    }
                    Ok(cmd) => {
                        service.handle(cmd.into()).await;
                    }
                    Err(e) => {
                        send(&mut wr, &error_event("parse_error", &format!("Failed to parse command: {}", e))).await?;
                    }
                }
            }
            received = events.recv() => {
                match received {
                    Ok(event) => send(&mut wr, &event).await?,
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        // Missed some changes: the current state covers them.
                        send(&mut wr, &Event::State(service.current_state().await)).await?;
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        }
    }

    Ok(())
}

/// Accept clients until `shutdown_rx` fires.
pub async fn run_listener(
    socket: ServiceSocket,
    service: Arc<Shared>,
    mut shutdown_rx: tokio::sync::broadcast::Receiver<()>,
) -> Result<()> {
    loop {
        tokio::select! {
            _ = shutdown_rx.recv() => {
                info!("Socket listener shutdown requested");
                break;
            }
            accepted = socket.accept() => {
                match accepted {
                    Ok(stream) => {
                        let token = socket.config().auth_token().clone();
                        let service = service.clone();
                        tokio::spawn(async move {
                            if let Err(e) = handle_client(stream, token, service).await {
                                warn!("Client handler error: {}", e);
                            }
                        });
                    }
                    Err(e) => {
                        error!("Socket accept error: {}", e);
                        return Err(e.into());
                    }
                }
            }
        }
    }
    socket.config().cleanup().await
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
    use crate::core::protocol::AuthToken;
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

        let metadata = fs::metadata(config.socket_path().parent().unwrap()).await.unwrap();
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
}
