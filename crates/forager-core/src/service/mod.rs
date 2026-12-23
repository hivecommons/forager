//! Background service, relay supervision, and the local Unix socket channel.

#[cfg(unix)]
pub mod client;
pub mod notify;
pub mod policy;
pub mod relay;
#[cfg(unix)]
mod runtime;
#[cfg(unix)]
pub mod socket;
pub mod state_machine;
pub mod update_check;

#[cfg(unix)]
pub use runtime::{
    ForagerService, ServiceOptions, Shared, ensure_service_running, get_service_state, send_command,
};

use crate::{protocol::Command, state::SetupPrerequisites};

/// Commands sent from window to service (internal representation).
#[derive(Debug, Clone)]
pub enum ServiceCommand {
    Hello {
        version: u32,
        token: String,
    },
    GetState,
    Start,
    Pause,
    Resume,
    SetNoNewTasks {
        enabled: bool,
    },
    Quit {
        finish_first: bool,
    },
    UpdateSettings {
        quota_reserve_percent: Option<u8>,
        start_at_login: Option<bool>,
    },
    SetRole {
        role: Option<String>,
    },
    SetModel {
        hive: String,
        model: String,
        effort: String,
    },
    JoinHive {
        hub: String,
        address: Option<String>,
        hive: String,
    },
    GiveConsent {
        hive: String,
        tool: String,
    },
    UpdateSetup {
        checks: SetupPrerequisites,
    },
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
            Command::JoinHive { hub, address, hive } => {
                ServiceCommand::JoinHive { hub, address, hive }
            }
            Command::SetReserve { percent } => ServiceCommand::UpdateSettings {
                quota_reserve_percent: Some(percent),
                start_at_login: None,
            },
            Command::SetRole { role } => ServiceCommand::SetRole { role },
            Command::SetModel { hive, model, effort } => {
                ServiceCommand::SetModel { hive, model, effort }
            }
            Command::GiveConsent { hive, tool } => ServiceCommand::GiveConsent { hive, tool },
            Command::UpdateSetup { checks } => ServiceCommand::UpdateSetup { checks },
            Command::StartSignIn { which } => match which {
                crate::protocol::SignInType::Github => ServiceCommand::UpdateSettings {
                    quota_reserve_percent: None,
                    start_at_login: None,
                }, // handled separately
                crate::protocol::SignInType::Claude => ServiceCommand::UpdateSettings {
                    quota_reserve_percent: None,
                    start_at_login: None,
                }, // handled separately
            },
        }
    }
}
