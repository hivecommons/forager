//! The window's side of the local channel: a client of the running service.
//!
//! The window never runs a service of its own. It reads the token the running
//! service wrote, connects to that service's socket and says hello.

use crate::core::protocol::{Command, CommandExt, Event, EventExt, PROTOCOL_VERSION};
use crate::core::state::ForagerState;
use anyhow::{Context, Result, anyhow};
use std::path::Path;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::time::{Duration, timeout};

const REPLY_TIMEOUT: Duration = Duration::from_secs(5);

/// Joining runs hivectl, which registers with the hive over the network.
const JOIN_REPLY_TIMEOUT: Duration = Duration::from_secs(120);

/// Starting work runs hivectl, which launches the relay's container and
/// waits for its first status.
const START_REPLY_TIMEOUT: Duration = Duration::from_secs(120);

/// Pausing runs hivectl, which stops the task's agent within its
/// ten-second limit and reads the relay's status back.
const PAUSE_REPLY_TIMEOUT: Duration = Duration::from_secs(30);

/// How long to wait for the service to answer `cmd`.
fn reply_timeout(cmd: &Command) -> Duration {
    match cmd {
        Command::JoinHive { .. } => JOIN_REPLY_TIMEOUT,
        Command::Start => START_REPLY_TIMEOUT,
        Command::Pause => PAUSE_REPLY_TIMEOUT,
        _ => REPLY_TIMEOUT,
    }
}

/// A connection to the running service.
pub struct ServiceClient {
    reader: BufReader<OwnedReadHalf>,
    writer: OwnedWriteHalf,
    state: ForagerState,
}

impl ServiceClient {
    /// Connect to the service whose socket and token are in `dir`.
    pub async fn connect(dir: &Path) -> Result<Self> {
        let token = tokio::fs::read_to_string(dir.join("token"))
            .await
            .context("The Forager service is not running (no token file)")?;
        let stream = UnixStream::connect(dir.join("socket"))
            .await
            .context("The Forager service is not running (cannot connect to its socket)")?;
        let (rd, writer) = stream.into_split();
        let mut client = Self {
            reader: BufReader::new(rd),
            writer,
            state: crate::service::state_machine::ServiceStateMachine::initial_state(),
        };

        client.state = client
            .exchange(&Command::Hello {
                version: PROTOCOL_VERSION,
                token: token.trim().to_string(),
            })
            .await?;
        Ok(client)
    }

    /// The service's state as of the last message from it.
    pub fn state(&self) -> &ForagerState {
        &self.state
    }

    /// Send one command and return its state snapshot. Consume the connection
    /// so a late reply after cancellation or timeout cannot answer another command.
    pub async fn send(mut self, cmd: Command) -> Result<ForagerState> {
        self.exchange(&cmd).await
    }

    async fn exchange(&mut self, cmd: &Command) -> Result<ForagerState> {
        timeout(reply_timeout(cmd), async {
            self.write(cmd).await?;
            self.read_reply().await
        })
        .await
        .context("Timed out waiting for the Forager service to reply")?
    }

    /// Wait for the next message from the service. `None` once it has closed
    /// the connection.
    pub async fn next_event(&mut self) -> Result<Option<Event>> {
        let mut line = String::new();
        if self.reader.read_line(&mut line).await? == 0 {
            return Ok(None);
        }
        let event = Event::from_line(&line).context("Unreadable message from the service")?;
        if let Event::State(state) = &event {
            self.state = state.clone();
        }
        Ok(Some(event))
    }

    async fn write(&mut self, cmd: &Command) -> Result<()> {
        self.writer.write_all(cmd.to_line()?.as_bytes()).await?;
        self.writer.flush().await?;
        Ok(())
    }

    /// Observer events can precede the terminal reply on the same socket.
    async fn read_reply(&mut self) -> Result<ForagerState> {
        loop {
            match self.next_event().await? {
                None => return Err(anyhow!("The Forager service closed the connection")),
                Some(Event::Reply(state)) => return Ok(state),
                Some(Event::Error { code, text }) => return Err(anyhow!("{text} ({code})")),
                Some(Event::VersionMismatch {
                    min_version,
                    max_version,
                }) => {
                    return Err(anyhow!(
                        "The Forager service speaks protocol versions {min_version} to {max_version}, not {PROTOCOL_VERSION}"
                    ));
                }
                Some(Event::State(_) | Event::Notice { .. }) => {}
            }
        }
    }
}

/// Connect to the service in `dir`, send one command and return the state
/// after it.
pub async fn send_command_in(dir: &Path, cmd: Command) -> Result<ForagerState> {
    ServiceClient::connect(dir).await?.send(cmd).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::protocol::AuthToken;
    use crate::service::{
        ForagerService, ServiceOptions, socket::SocketConfig, state_machine::ServiceStateMachine,
    };
    use tokio::time::{Duration, timeout};

    #[tokio::test]
    async fn concurrent_commands_get_their_own_replies() {
        let dir = tempfile::tempdir().unwrap();
        let service = ForagerService::start_with(
            SocketConfig::in_dir(dir.path(), AuthToken::new()),
            ServiceOptions {
                hive: Some(std::sync::Arc::new(
                    crate::core::hive::fake::FakeHiveClient::new(),
                )),
                ..ServiceOptions::default()
            },
        )
        .await
        .unwrap();
        let mut watcher = ServiceClient::connect(dir.path()).await.unwrap();
        let starter = ServiceClient::connect(dir.path()).await.unwrap();
        let joiner = ServiceClient::connect(dir.path()).await.unwrap();
        let (start, joined) = timeout(Duration::from_secs(2), async {
            tokio::join!(
                starter.send(Command::Start),
                joiner.send(Command::JoinHive {
                    hub: "https://hub.example.com".into(),
                    hive: "bees".into(),
                })
            )
        })
        .await
        .unwrap();
        assert!(start.unwrap_err().to_string().contains("SETUP_INCOMPLETE"));
        assert_eq!(joined.unwrap().hive.unwrap().hive_name, "bees");
        let event = timeout(Duration::from_secs(2), watcher.next_event())
            .await
            .unwrap()
            .unwrap();
        assert!(
            matches!(event, Some(Event::State(s)) if s.hive.as_ref().is_some_and(|h| h.hive_name == "bees"))
        );
        service.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn unreadable_command_returns_parse_error() {
        let dir = tempfile::tempdir().unwrap();
        let service = ForagerService::start(SocketConfig::in_dir(dir.path(), AuthToken::new()))
            .await
            .unwrap();
        let mut client = ServiceClient::connect(dir.path()).await.unwrap();
        client
            .writer
            .write_all(b"{\"type\":\"FutureCommand\"}\n")
            .await
            .unwrap();
        let error = timeout(Duration::from_secs(2), client.read_reply())
            .await
            .expect("parse error did not finish the reply")
            .unwrap_err();
        assert!(error.to_string().contains("parse_error"), "{error}");
        service.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn service_rejects_the_old_reply_protocol() {
        let dir = tempfile::tempdir().unwrap();
        let service = ForagerService::start(SocketConfig::in_dir(dir.path(), AuthToken::new()))
            .await
            .unwrap();
        let stream = UnixStream::connect(service.socket_path()).await.unwrap();
        let (rd, mut writer) = stream.into_split();
        let hello = Command::Hello {
            version: 1,
            token: service.auth_token().to_string(),
        };
        writer
            .write_all(hello.to_line().unwrap().as_bytes())
            .await
            .unwrap();
        let line = timeout(
            Duration::from_secs(2),
            BufReader::new(rd).lines().next_line(),
        )
        .await
        .unwrap()
        .unwrap()
        .unwrap();
        assert!(matches!(
            Event::from_line(&line).unwrap(),
            Event::VersionMismatch {
                min_version: 2,
                max_version: 2
            }
        ));
        service.shutdown().await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn silent_service_hello_times_out() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("token"), "test-token").unwrap();
        // Keep the socket open without answering Hello.
        let _listener = tokio::net::UnixListener::bind(dir.path().join("socket")).unwrap();
        let error = timeout(Duration::from_secs(30), ServiceClient::connect(dir.path()))
            .await
            .expect("hello exceeded its deadline")
            .err()
            .expect("silent hello succeeded");
        assert!(error.to_string().contains("Timed out"), "{error}");
    }

    #[tokio::test(start_paused = true)]
    async fn silent_service_times_out() {
        let (stream, _silent_peer) = UnixStream::pair().unwrap();
        let (rd, writer) = stream.into_split();
        let client = ServiceClient {
            reader: BufReader::new(rd),
            writer,
            state: ServiceStateMachine::initial_state(),
        };
        // Start has its own, much longer wait, so a command with the
        // ordinary one stands in here.
        let error = timeout(Duration::from_secs(30), client.send(Command::Pause))
            .await
            .expect("command exceeded its deadline")
            .unwrap_err();
        assert!(error.to_string().contains("Timed out"), "{error}");
    }
}
