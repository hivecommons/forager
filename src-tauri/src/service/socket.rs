//! Unix socket communication with token authentication.

use crate::core::protocol::{Command, Event, AuthToken, PROTOCOL_VERSION, CommandExt, EventExt};
use anyhow::{anyhow, Context, Result};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use tokio::fs;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::mpsc;
use tracing::{error, info, warn};

/// Socket configuration.
#[derive(Debug, Clone)]
pub struct SocketConfig {
    socket_path: PathBuf,
    token_path: PathBuf,
    auth_token: AuthToken,
}

impl SocketConfig {
    /// Create a new socket configuration.
    pub fn new(auth_token: AuthToken) -> Result<Self> {
        let runtime_dir = std::env::var("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| {
                let uid = unsafe { libc::getuid() };
                PathBuf::from(format!("/run/user/{}", uid))
            });

        let forager_dir = runtime_dir.join("forager");
        let socket_path = forager_dir.join("socket");
        let token_path = forager_dir.join("token");

        Ok(Self {
            socket_path,
            token_path,
            auth_token,
        })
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
        fs::create_dir_all(&self.socket_path.parent().unwrap())
            .await
            .context("Failed to create socket directory")?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = fs::metadata(&self.socket_path.parent().unwrap())
                .await?
                .permissions();
            perms.set_mode(0o700);
            fs::set_permissions(&self.socket_path.parent().unwrap(), perms).await?;
        }

        Ok(())
    }

    /// Write the auth token to the token file (0600).
    pub async fn write_token(&self) -> Result<()> {
        let token_content = self.auth_token.to_string();
        fs::write(&self.token_path, token_content)
            .await
            .context("Failed to write token file")?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = fs::metadata(&self.token_path).await?.permissions();
            perms.set_mode(0o600);
            fs::set_permissions(&self.token_path, perms).await?;
        }

        Ok(())
    }

    /// Clean up socket and token files.
    pub async fn cleanup(&self) -> Result<()> {
        let _ = fs::remove_file(&self.socket_path).await;
        let _ = fs::remove_file(&self.token_path).await;
        Ok(())
    }
}

/// Service socket for accepting client connections.
pub struct ServiceSocket {
    config: SocketConfig,
    listener: UnixListener,
}

impl ServiceSocket {
    /// Create and bind the service socket.
    pub async fn new(config: SocketConfig) -> Result<Self> {
        config.ensure_dir().await?;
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
        })
    }

    pub fn config(&self) -> &SocketConfig {
        &self.config
    }

    /// Run the socket listener, sending commands via the provided channel.
    pub async fn run_listener(
        &mut self,
        cmd_tx: mpsc::UnboundedSender<Command>,
        shutdown_rx: &mut tokio::sync::broadcast::Receiver<()>,
    ) -> Result<()> {
        loop {
            tokio::select! {
                _ = shutdown_rx.recv() => {
                    info!("Socket listener shutdown requested");
                    break;
                }
                accept_result = self.listener.accept() => {
                    match accept_result {
                        Ok((stream, _)) => {
                            let config = self.config.clone();
                            let tx = cmd_tx.clone();
                            tokio::spawn(async move {
                                if let Err(e) = handle_client(stream, config, tx).await {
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
        Ok(())
    }

    /// Close the socket and clean up.
    pub async fn close(&self) -> Result<()> {
        self.config.cleanup().await
    }
}

/// Handle a single client connection.
async fn handle_client(
    mut stream: UnixStream,
    config: SocketConfig,
    tx: mpsc::UnboundedSender<Command>,
) -> Result<()> {
    let (rd, mut wr) = stream.split();
    let mut reader = BufReader::new(rd);
    let mut line = String::new();

    // First message must be Hello with valid token
    line.clear();
    let bytes_read = reader.read_line(&mut line).await?;
    if bytes_read == 0 {
        return Ok(());
    }

    let hello: Command = match Command::from_line(&line) {
        Ok(cmd) => cmd,
        Err(e) => {
            send_error(&mut wr, "invalid_hello", &format!("Invalid hello message: {}", e)).await?;
            return Ok(());
        }
    };

    // Verify hello
    let (version, token) = match hello {
        Command::Hello { version, token } => (version, token),
        _ => {
            send_error(&mut wr, "expected_hello", "First message must be hello").await?;
            return Ok(());
        }
    };

    if version != PROTOCOL_VERSION {
        send_error(
            &mut wr,
            "version_mismatch",
            &format!("Protocol version mismatch: expected {}, got {}", PROTOCOL_VERSION, version),
        )
        .await?;
        return Ok(());
    }

    if !config.auth_token().verify(&token) {
        send_error(&mut wr, "auth_failed", "Invalid authentication token").await?;
        return Ok(());
    }

    // Send hello response with current state
    let hello_response = Event::State(ServiceStateMachine::initial_state());
    let response_json = hello_response.to_line()?;
    wr.write_all(response_json.as_bytes()).await?;
    wr.flush().await?;

    // Handle subsequent messages
    loop {
        line.clear();
        let bytes_read = reader.read_line(&mut line).await?;
        if bytes_read == 0 {
            break;
        }

        let cmd: Command = match Command::from_line(&line) {
            Ok(cmd) => cmd,
            Err(e) => {
                send_error(&mut wr, "parse_error", &format!("Failed to parse command: {}", e)).await?;
                continue;
            }
        };

        // Forward to state machine via channel
        let _ = tx.send(cmd);

        // Send acknowledgment
        let ack = Event::State(ServiceStateMachine::initial_state());
        let ack_json = ack.to_line()?;
        wr.write_all(ack_json.as_bytes()).await?;
        wr.flush().await?;
    }

    Ok(())
}

/// Send an error event to the client.
async fn send_error(
    wr: &mut tokio::net::unix::WriteHalf<'_>,
    code: &str,
    message: &str,
) -> Result<()> {
    let error_event = Event::Error {
        code: code.to_string(),
        text: message.to_string(),
    };
    let json = error_event.to_line()?;
    wr.write_all(json.as_bytes()).await?;
    wr.flush().await?;
    Ok(())
}

// Need to import ForagerState and initial_state helper
use crate::core::state::ForagerState;
use crate::service::state_machine::ServiceStateMachine;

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
        // Built by hand so the test does not change XDG_RUNTIME_DIR for the
        // tests running beside it.
        let dir = tempdir().unwrap();
        let forager_dir = dir.path().join("forager");
        let config = SocketConfig {
            socket_path: forager_dir.join("socket"),
            token_path: forager_dir.join("token"),
            auth_token: AuthToken::new(),
        };
        config.ensure_dir().await.unwrap();

        let metadata = fs::metadata(config.socket_path().parent().unwrap()).await.unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            assert_eq!(metadata.mode() & 0o777, 0o700);
        }
    }
}
