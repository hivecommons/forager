//! Background service and local channel implementation.

pub mod socket;
pub mod state_machine;

use crate::core::{
    protocol::{Command, Event, AuthToken, PROTOCOL_VERSION, CommandExt, EventExt},
    state::ForagerState,
};
use crate::service::socket::{ServiceSocket, SocketConfig};
use crate::service::state_machine::ServiceStateMachine;
use anyhow::Result;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::{mpsc, Mutex, broadcast};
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
            Command::Pause => ServiceCommand::Pause,
            Command::Resume => ServiceCommand::Resume,
            Command::NoNewTasks => ServiceCommand::SetNoNewTasks { enabled: true },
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

/// Background service handle.
#[derive(Clone)]
pub struct ForagerService {
    state_machine: Arc<Mutex<ServiceStateMachine>>,
    socket: Arc<Mutex<ServiceSocket>>,
    auth_token: AuthToken,
    shutdown_tx: broadcast::Sender<()>,
}

impl ForagerService {
    /// Create and start the background service.
    pub async fn new() -> Result<Self> {
        let auth_token = AuthToken::new();
        let config = SocketConfig::new(auth_token.clone())?;
        let socket = Arc::new(Mutex::new(ServiceSocket::new(config).await?));

        let (shutdown_tx, _shutdown_rx) = broadcast::channel::<()>(16);

        let state_machine = Arc::new(Mutex::new(ServiceStateMachine::new(
            auth_token.clone(),
            shutdown_tx.clone(),
        )));

        // Socket event loop - run listener in a separate task that sends commands via channel
        let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel::<Command>();
        let socket_for_listener = socket.clone();
        let mut shutdown_rx_listener = shutdown_tx.subscribe();
        tokio::spawn(async move {
            let mut listener_socket = socket_for_listener.lock().await;
            let _ = listener_socket.run_listener(cmd_tx, &mut shutdown_rx_listener).await;
        });

        // Command processing loop
        let state_machine_clone = state_machine.clone();
        let mut shutdown_rx_cmd = shutdown_tx.subscribe();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = shutdown_rx_cmd.recv() => {
                        info!("Service shutdown requested");
                        break;
                    }
                    Some(cmd) = cmd_rx.recv() => {
                        let mut sm = state_machine_clone.lock().await;
                        if let Err(e) = sm.handle_command(cmd.into()).await {
                            error!("Command handling error: {}", e);
                        }
                    }
                }
            }
        });

        info!("Forager service started on {}", socket.lock().await.config().socket_path().display());

        Ok(Self {
            state_machine,
            socket,
            auth_token,
            shutdown_tx,
        })
    }

    /// Get the auth token for client connections.
    pub fn auth_token(&self) -> &AuthToken {
        &self.auth_token
    }

    /// Get the socket path for client connections.
    pub async fn socket_path(&self) -> PathBuf {
        self.socket.lock().await.config().socket_path().clone()
    }

    /// Send a command to the service.
    pub async fn send_command(&self, cmd: ServiceCommand) -> Result<()> {
        let mut sm = self.state_machine.lock().await;
        sm.handle_command(cmd).await
    }

    /// Get current state.
    pub async fn get_state(&self) -> ForagerState {
        let sm = self.state_machine.lock().await;
        sm.current_state().clone()
    }

    /// Shutdown the service.
    pub async fn shutdown(&self) -> Result<()> {
        self.shutdown_tx.send(()).ok();
        self.socket.lock().await.close().await?;
        Ok(())
    }
}

/// Global service instance for window mode.
static SERVICE_INSTANCE: Mutex<Option<Arc<ForagerService>>> = Mutex::const_new(None);

/// Get or create the service instance (window mode).
pub async fn get_or_create_service() -> Result<Arc<ForagerService>> {
    let mut guard = SERVICE_INSTANCE.lock().await;
    if let Some(svc) = guard.as_ref() {
        return Ok(svc.clone());
    }

    let svc = Arc::new(ForagerService::new().await?);
    *guard = Some(svc.clone());
    Ok(svc)
}

/// Get service state (for commands).
pub async fn get_service_state() -> ForagerState {
    match get_or_create_service().await {
        Ok(svc) => svc.get_state().await,
        Err(_) => ServiceStateMachine::initial_state(),
    }
}

/// Send a command to the service.
pub async fn send_command(cmd: ServiceCommand) -> Result<(), String> {
    let svc = get_or_create_service().await.map_err(|e| e.to_string())?;
    svc.send_command(cmd).await.map_err(|e| e.to_string())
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
        let service = ForagerService::new().await?;

        *SERVICE_INSTANCE.lock().await = Some(Arc::new(service.clone()));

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

    #[test]
    fn command_conversion() {
        let cmd = Command::Hello {
            version: 1,
            token: "test".into(),
        };
        let svc_cmd: ServiceCommand = cmd.into();
        assert!(matches!(svc_cmd, ServiceCommand::Hello { version: 1, .. }));
    }
}
