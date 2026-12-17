//! Background service and local channel implementation.

pub mod client;
pub mod socket;
pub mod state_machine;

use crate::core::{
    protocol::{AuthToken, Command, Event},
    state::ForagerState,
};
use crate::service::client::ServiceClient;
use crate::service::socket::{AlreadyRunning, ServiceSocket, SocketConfig};
use crate::service::state_machine::ServiceStateMachine;
use anyhow::Result;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::{Mutex, broadcast};
use tokio::task::JoinHandle;
use tracing::{error, info, warn};

/// Commands sent from window to service (internal representation).
#[derive(Debug, Clone)]
pub enum ServiceCommand {
    Hello { version: u32, token: String },
    GetState,
    Start,
    Pause,
    Resume,
    SetNoNewTasks { enabled: bool },
    Quit { finish_first: bool },
    UpdateSettings {
        quota_reserve_percent: Option<u8>,
        start_at_login: Option<bool>,
    },
    JoinHive { hub: String, hive: String },
    GiveConsent { hive: String, tool: String },
    Shutdown,
}

/// Convert from protocol Command to ServiceCommand.
impl From<Command> for ServiceCommand {
    fn from(cmd: Command) -> Self {
        match cmd {
            Command::Hello { version, token } => ServiceCommand::Hello { version, token },
            Command::Start => ServiceCommand::Start,
            Command::Pause => ServiceCommand::Pause,
            Command::Resume => ServiceCommand::Resume,
            Command::NoNewTasks => ServiceCommand::SetNoNewTasks { enabled: true },
            Command::AllowNewTasks => ServiceCommand::SetNoNewTasks { enabled: false },
            Command::Quit { finish_first } => ServiceCommand::Quit { finish_first },
            Command::JoinHive { hub, hive } => ServiceCommand::JoinHive { hub, hive },
            Command::SetReserve { percent } => ServiceCommand::UpdateSettings {
                quota_reserve_percent: Some(percent),
                start_at_login: None,
            },
            Command::GiveConsent { hive, tool } => ServiceCommand::GiveConsent { hive, tool },
            Command::StartSignIn { which } => match which {
                crate::core::protocol::SignInType::Github => ServiceCommand::UpdateSettings {
                    quota_reserve_percent: None,
                    start_at_login: None,
                }, // handled separately
                crate::core::protocol::SignInType::Claude => ServiceCommand::UpdateSettings {
                    quota_reserve_percent: None,
                    start_at_login: None,
                }, // handled separately
            },
        }
    }
}

/// What the service shares with the handlers of its client connections.
pub struct Shared {
    state_machine: Mutex<ServiceStateMachine>,
    /// Every command's events, in the order the commands were handled.
    events: broadcast::Sender<Event>,
}

impl Shared {
    /// The service's current state.
    pub async fn current_state(&self) -> ForagerState {
        self.state_machine.lock().await.current_state().clone()
    }

    /// Handle a command and send its events to every connected client. The
    /// events always end with the state after the command, which is the
    /// sender's reply. Returns the events.
    pub async fn handle(&self, cmd: ServiceCommand) -> Vec<Event> {
        let mut sm = self.state_machine.lock().await;
        let mut events = match sm.handle_command(cmd).await {
            Ok(events) => events,
            Err(e) => {
                error!("Command handling error: {}", e);
                vec![Event::Error {
                    code: "command_failed".to_string(),
                    text: e.to_string(),
                }]
            }
        };
        if !matches!(events.last(), Some(Event::State(_))) {
            events.push(Event::State(sm.current_state().clone()));
        }
        // Sent while the state machine is still locked, so every client sees
        // changes in the order they were made.
        for event in &events {
            let _ = self.events.send(event.clone());
        }
        events
    }

    /// Subscribe to the events of every client's commands.
    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }
}

/// The background service: owns the state and the socket windows connect to.
pub struct ForagerService {
    shared: Arc<Shared>,
    config: SocketConfig,
    shutdown_tx: broadcast::Sender<()>,
    listener: Mutex<Option<JoinHandle<Result<()>>>>,
}

impl ForagerService {
    /// Start the background service on the default socket.
    pub async fn new() -> Result<Self> {
        Self::start(SocketConfig::new(AuthToken::new())?).await
    }

    /// Start the background service on `config`'s socket. Fails with
    /// [`AlreadyRunning`], leaving the running service's socket and token
    /// alone, when another service owns it.
    pub async fn start(config: SocketConfig) -> Result<Self> {
        let socket = ServiceSocket::new(config.clone()).await?;

        let (shutdown_tx, _) = broadcast::channel::<()>(16);
        let (events, _) = broadcast::channel(256);
        let shared = Arc::new(Shared {
            state_machine: Mutex::new(ServiceStateMachine::new(
                config.auth_token().clone(),
                shutdown_tx.clone(),
            )),
            events,
        });

        // The listener task owns the socket outright: nothing else locks it.
        let listener = tokio::spawn(socket::run_listener(
            socket,
            shared.clone(),
            shutdown_tx.subscribe(),
        ));

        info!("Forager service started on {}", config.socket_path().display());

        Ok(Self {
            shared,
            config,
            shutdown_tx,
            listener: Mutex::new(Some(listener)),
        })
    }

    /// Get the auth token for client connections.
    pub fn auth_token(&self) -> &AuthToken {
        self.config.auth_token()
    }

    /// Get the socket path for client connections.
    pub fn socket_path(&self) -> PathBuf {
        self.config.socket_path().clone()
    }

    /// Send a command to the service from inside its own process.
    pub async fn send_command(&self, cmd: ServiceCommand) -> Result<()> {
        let events = self.shared.handle(cmd).await;
        match events.into_iter().find(|e| matches!(e, Event::Error { code, .. } if code == "command_failed")) {
            Some(Event::Error { text, .. }) => Err(anyhow::anyhow!(text)),
            _ => Ok(()),
        }
    }

    /// Get current state.
    pub async fn get_state(&self) -> ForagerState {
        self.shared.current_state().await
    }

    /// Stop accepting clients, remove the socket and token, and release the
    /// socket for the next service.
    pub async fn shutdown(&self) -> Result<()> {
        self.shutdown_tx.send(()).ok();
        if let Some(listener) = self.listener.lock().await.take() {
            listener.await??;
        }
        Ok(())
    }
}

/// Read the running service's state over its socket (window mode).
pub async fn get_service_state() -> Result<ForagerState, String> {
    ServiceClient::connect(&socket::default_dir())
        .await
        .map(|client| client.state().clone())
        .map_err(|e| e.to_string())
}

/// Send a command to the running service over its socket (window mode).
/// Returns the service's state after the command.
pub async fn send_command(cmd: Command) -> Result<ForagerState, String> {
    client::send_command_in(&socket::default_dir(), cmd)
        .await
        .map_err(|e| e.to_string())
}

/// Pass the running service's state to the window as it changes, as the
/// `forager://state` event. Reconnects when the service restarts.
pub async fn watch_state(app_handle: tauri::AppHandle) {
    use tauri::Emitter;

    loop {
        match ServiceClient::connect(&socket::default_dir()).await {
            Ok(mut client) => {
                let _ = app_handle.emit("forager://state", client.state());
                loop {
                    match client.next_event().await {
                        Ok(Some(Event::State(state))) => {
                            let _ = app_handle.emit("forager://state", &state);
                        }
                        Ok(Some(_)) => {}
                        Ok(None) => break,
                        Err(e) => {
                            warn!("Lost the service connection: {}", e);
                            break;
                        }
                    }
                }
            }
            Err(e) => warn!("Cannot connect to the service: {}", e),
        }
        tokio::time::sleep(tokio::time::Duration::from_secs(1)).await;
    }
}

/// Run the service in --service mode (background process).
pub fn run_service(_app_handle: tauri::AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    use tracing_subscriber::{fmt, EnvFilter};
    fmt()
        .with_env_filter(EnvFilter::new("forager=info,tauri=warn"))
        .with_writer(std::io::stderr)
        .init();

    info!("Starting Forager background service");

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;

    rt.block_on(async {
        let service = match ForagerService::new().await {
            Ok(service) => service,
            Err(e) if e.is::<AlreadyRunning>() => {
                info!("A Forager service is already running; leaving it be");
                std::process::exit(0);
            }
            Err(e) => return Err(e),
        };

        tokio::signal::ctrl_c().await?;
        info!("Shutdown signal received");

        service.shutdown().await?;
        Ok::<(), anyhow::Error>(())
    })?;

    Ok(())
}

/// Ensure the background service is running (window mode).
pub async fn ensure_service_running(_app_handle: &tauri::AppHandle) -> Result<()> {
    let config = SocketConfig::new(AuthToken::new())?;
    let socket_path = config.socket_path();

    if tokio::net::UnixStream::connect(socket_path).await.is_ok() {
        info!("Service already running");
        return Ok(());
    }

    info!("Starting background service");
    let exe = std::env::current_exe()?;
    let mut cmd = tokio::process::Command::new(exe);
    cmd.arg("--service")
        .stdin(std::process::Stdio::null())
        // Not piped: nothing reads the pipes, and the service would die on its
        // first log line once they close.
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()?;

    for _ in 0..50 {
        tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;
        if tokio::net::UnixStream::connect(socket_path).await.is_ok() {
            info!("Service started successfully");
            return Ok(());
        }
    }

    Err(anyhow::anyhow!("Service failed to start within timeout"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::protocol::Command;
    use tempfile::tempdir;
    use tokio::time::{Duration, timeout};

    #[test]
    fn command_conversion() {
        let cmd = Command::Hello {
            version: 1,
            token: "test".into(),
        };
        let svc_cmd: ServiceCommand = cmd.into();
        assert!(matches!(svc_cmd, ServiceCommand::Hello { version: 1, .. }));
    }

    async fn start_in(dir: &std::path::Path) -> Result<ForagerService> {
        ForagerService::start(SocketConfig::in_dir(dir, AuthToken::new())).await
    }

    fn join(hive: &str) -> Command {
        Command::JoinHive {
            hub: "https://hub.example.com".into(),
            hive: hive.into(),
        }
    }

    #[tokio::test]
    async fn window_command_changes_the_running_service() {
        let dir = tempdir().unwrap();
        let service = start_in(dir.path()).await.unwrap();

        // Sent the way the window's commands send it.
        let reply = client::send_command_in(dir.path(), join("bees")).await.unwrap();

        assert_eq!(reply.hive.as_ref().map(|h| h.hive_name.as_str()), Some("bees"));
        let state = service.get_state().await;
        assert_eq!(state.hive.as_ref().map(|h| h.hive_name.as_str()), Some("bees"));
        service.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn reopened_window_sees_the_current_state() {
        let dir = tempdir().unwrap();
        let service = start_in(dir.path()).await.unwrap();

        let mut first = ServiceClient::connect(dir.path()).await.unwrap();
        first.send(join("bees")).await.unwrap();
        drop(first);

        let reopened = ServiceClient::connect(dir.path()).await.unwrap();
        assert_eq!(
            reopened.state().hive.as_ref().map(|h| h.hive_name.as_str()),
            Some("bees")
        );
        service.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn changes_reach_every_connected_window() {
        let dir = tempdir().unwrap();
        let service = start_in(dir.path()).await.unwrap();

        let mut watcher = ServiceClient::connect(dir.path()).await.unwrap();
        let mut sender = ServiceClient::connect(dir.path()).await.unwrap();
        sender.send(join("bees")).await.unwrap();

        let event = timeout(Duration::from_secs(5), watcher.next_event())
            .await
            .expect("no event reached the other window")
            .unwrap();
        match event {
            Some(Event::State(state)) => {
                assert_eq!(state.hive.map(|h| h.hive_name), Some("bees".to_string()))
            }
            other => panic!("expected a state event, got {other:?}"),
        }
        service.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn second_service_leaves_the_first_alone() {
        let dir = tempdir().unwrap();
        let service = start_in(dir.path()).await.unwrap();
        let mut client = ServiceClient::connect(dir.path()).await.unwrap();

        let second = start_in(dir.path()).await;
        let err = second.err().expect("a second service started");
        assert!(err.is::<AlreadyRunning>(), "unexpected error: {err}");

        // The first service's token and socket are untouched.
        let token = tokio::fs::read_to_string(dir.path().join("token")).await.unwrap();
        assert_eq!(token, service.auth_token().to_string());
        let reply = client.send(join("bees")).await.unwrap();
        assert!(reply.hive.is_some());
        let fresh = ServiceClient::connect(dir.path()).await.unwrap();
        assert!(fresh.state().hive.is_some());
        service.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn service_can_start_again_after_shutdown() {
        let dir = tempdir().unwrap();
        let service = start_in(dir.path()).await.unwrap();
        service.shutdown().await.unwrap();
        assert!(!dir.path().join("socket").exists());
        assert!(!dir.path().join("token").exists());

        let again = start_in(dir.path()).await.unwrap();
        ServiceClient::connect(dir.path()).await.unwrap();
        again.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn window_without_a_service_gets_an_error() {
        let dir = tempdir().unwrap();
        assert!(ServiceClient::connect(dir.path()).await.is_err());
    }
}
