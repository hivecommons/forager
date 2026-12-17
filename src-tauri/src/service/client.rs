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

        client
            .write(&Command::Hello {
                version: PROTOCOL_VERSION,
                token: token.trim().to_string(),
            })
            .await?;
        client.read_reply().await?;
        Ok(client)
    }

    /// The service's state as of the last message from it.
    pub fn state(&self) -> &ForagerState {
        &self.state
    }

    /// Send a command and return the service's state after it.
    pub async fn send(&mut self, cmd: Command) -> Result<ForagerState> {
        self.write(&cmd).await?;
        self.read_reply().await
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

    /// Read up to and including the state that ends the service's reply. An
    /// error before it fails the reply.
    async fn read_reply(&mut self) -> Result<ForagerState> {
        let mut failure = None;
        loop {
            match self.next_event().await? {
                None => {
                    return Err(failure.unwrap_or_else(|| anyhow!("The Forager service closed the connection")));
                }
                Some(Event::State(state)) => {
                    return match failure {
                        Some(e) => Err(e),
                        None => Ok(state),
                    };
                }
                Some(Event::Error { code, text }) => {
                    if failure.is_none() {
                        failure = Some(anyhow!("{text} ({code})"));
                    }
                }
                Some(Event::VersionMismatch { min_version, max_version }) => {
                    return Err(anyhow!(
                        "The Forager service speaks protocol versions {min_version} to {max_version}, not {PROTOCOL_VERSION}"
                    ));
                }
                Some(Event::Notice { .. }) => {}
            }
        }
    }
}

/// Connect to the service in `dir`, send one command and return the state
/// after it.
pub async fn send_command_in(dir: &Path, cmd: Command) -> Result<ForagerState> {
    ServiceClient::connect(dir).await?.send(cmd).await
}
