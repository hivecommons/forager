//! Background service, relay supervision, and the local Unix socket channel.

#[cfg(unix)]
pub mod client;
pub mod notify;
pub mod policy;
pub mod relay;
#[cfg(test)]
mod reserve_tests;
#[cfg(unix)]
mod runtime;
#[cfg(unix)]
pub mod socket;
pub mod state_machine;
pub mod update_check;

#[cfg(unix)]
pub use runtime::{
    ForagerService, ServiceOptions, Shared, end_service, ensure_service_running, get_service_state,
    replace_other_build, replace_other_build_in, send_command, wait_for_service_end,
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
    ResumeLending,
    Pause,
    Resume,
    SetNoNewTasks {
        enabled: bool,
    },
    Quit {
        finish_first: bool,
    },
    /// Take a named relay that ended off the list.
    Dismiss {
        name: String,
    },
    /// Forget the relays that ran until a restart.
    DismissNotStartedAgain,
    /// Take back a quit that waits for its task.
    KeepContributing,
    /// Stop every relay, then end the service.
    Exit {
        finish_first: bool,
        anyway: bool,
    },
    /// Stop every relay because the service ends without the contributor
    /// asking: a logout, or a newer window taking over. Unlike `Quit`, the
    /// next service says that lending was interrupted.
    StopForShutdown,
    UpdateSettings {
        quota_reserve_percent: Option<u8>,
        start_at_login: Option<bool>,
        skin: Option<String>,
    },
    SetRole {
        role: Option<String>,
    },
    SetModel {
        hive: String,
        model: String,
        effort: String,
    },
    SetDefaultModel {
        model: String,
        effort: String,
    },
    SetTool {
        hive: Option<String>,
        tool: String,
    },
    SetLimits {
        hive: Option<String>,
        limits: crate::settings::RelayLimits,
    },
    SetTaskLimit {
        tool: String,
        limit: u32,
    },
    SetToolKey {
        tool: String,
        name: String,
        key: crate::keys::EnteredKey,
    },
    RemoveToolKey {
        tool: String,
        name: String,
    },
    SetToolAddress {
        tool: String,
        address: String,
    },
    JoinHive {
        hub: String,
        address: Option<String>,
        hive: String,
    },
    AcceptHttp {
        hive: String,
        address: String,
    },
    GiveConsent {
        statement: u32,
    },
    UpdateSetup {
        checks: SetupPrerequisites,
    },
    /// The same commands, aimed at one named relay instead of the joined
    /// hive's own. The name is the hivectl relay name.
    StartNamed {
        name: String,
    },
    PauseNamed {
        name: String,
    },
    ResumeNamed {
        name: String,
    },
    SetNoNewTasksNamed {
        name: String,
        enabled: bool,
    },
    QuitNamed {
        name: String,
        finish_first: bool,
    },
    KeepContributingNamed {
        name: String,
    },
    SetRoleNamed {
        name: String,
        role: Option<String>,
    },
    /// Save a second, named relay for the joined hive, with its own role,
    /// model, effort and AI tool.
    AddRelay {
        name: String,
        role: Option<String>,
        model: String,
        effort: String,
        tool: Option<String>,
    },
    /// Save the role, model, effort and limits of the relay `name`.
    EditRelay {
        name: String,
        role: Option<String>,
        model: String,
        effort: String,
        limits: crate::settings::RelayLimits,
        copies: Option<u32>,
    },
    /// Remove the relay saved as `name`, stopping it first if Forager runs it.
    RemoveRelay {
        name: String,
    },
    Shutdown,
}

impl ServiceCommand {
    /// The variant name, for the log lines the service writes at INFO and
    /// above. The payload is not safe to log there: `Hello` carries the auth
    /// token and keys are entered through here too.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Hello { .. } => "Hello",
            Self::GetState { .. } => "GetState",
            Self::Start { .. } => "Start",
            Self::ResumeLending { .. } => "ResumeLending",
            Self::Pause { .. } => "Pause",
            Self::Resume { .. } => "Resume",
            Self::SetNoNewTasks { .. } => "SetNoNewTasks",
            Self::Quit { .. } => "Quit",
            Self::Dismiss { .. } => "Dismiss",
            Self::DismissNotStartedAgain { .. } => "DismissNotStartedAgain",
            Self::KeepContributing { .. } => "KeepContributing",
            Self::Exit { .. } => "Exit",
            Self::StopForShutdown { .. } => "StopForShutdown",
            Self::UpdateSettings { .. } => "UpdateSettings",
            Self::SetRole { .. } => "SetRole",
            Self::SetModel { .. } => "SetModel",
            Self::SetDefaultModel { .. } => "SetDefaultModel",
            Self::SetTool { .. } => "SetTool",
            Self::SetLimits { .. } => "SetLimits",
            Self::SetTaskLimit { .. } => "SetTaskLimit",
            Self::SetToolKey { .. } => "SetToolKey",
            Self::RemoveToolKey { .. } => "RemoveToolKey",
            Self::SetToolAddress { .. } => "SetToolAddress",
            Self::JoinHive { .. } => "JoinHive",
            Self::AcceptHttp { .. } => "AcceptHttp",
            Self::GiveConsent { .. } => "GiveConsent",
            Self::UpdateSetup { .. } => "UpdateSetup",
            Self::StartNamed { .. } => "StartNamed",
            Self::PauseNamed { .. } => "PauseNamed",
            Self::ResumeNamed { .. } => "ResumeNamed",
            Self::SetNoNewTasksNamed { .. } => "SetNoNewTasksNamed",
            Self::QuitNamed { .. } => "QuitNamed",
            Self::KeepContributingNamed { .. } => "KeepContributingNamed",
            Self::SetRoleNamed { .. } => "SetRoleNamed",
            Self::AddRelay { .. } => "AddRelay",
            Self::EditRelay { .. } => "EditRelay",
            Self::RemoveRelay { .. } => "RemoveRelay",
            Self::Shutdown { .. } => "Shutdown",
        }
    }
}

/// Convert from protocol Command to ServiceCommand.
impl From<Command> for ServiceCommand {
    fn from(cmd: Command) -> Self {
        match cmd {
            Command::Hello { version, token } => ServiceCommand::Hello { version, token },
            Command::Start { relay: Some(name) } => ServiceCommand::StartNamed { name },
            Command::Start { relay: None } => ServiceCommand::Start,
            Command::ResumeLending => ServiceCommand::ResumeLending,
            Command::Pause { relay: Some(name) } => ServiceCommand::PauseNamed { name },
            Command::Pause { relay: None } => ServiceCommand::Pause,
            Command::Resume { relay: Some(name) } => ServiceCommand::ResumeNamed { name },
            Command::Resume { relay: None } => ServiceCommand::Resume,
            Command::NoNewTasks {
                relay: Some(name),
            } => ServiceCommand::SetNoNewTasksNamed {
                name,
                enabled: true,
            },
            Command::NoNewTasks { relay: None } => ServiceCommand::SetNoNewTasks { enabled: true },
            Command::AllowNewTasks {
                relay: Some(name),
            } => ServiceCommand::SetNoNewTasksNamed {
                name,
                enabled: false,
            },
            Command::AllowNewTasks { relay: None } => {
                ServiceCommand::SetNoNewTasks { enabled: false }
            }
            Command::Quit {
                finish_first,
                relay: Some(name),
            } => ServiceCommand::QuitNamed {
                name,
                finish_first,
            },
            Command::Quit {
                finish_first,
                relay: None,
            } => ServiceCommand::Quit { finish_first },
            Command::Dismiss { relay } => ServiceCommand::Dismiss { name: relay },
            Command::DismissNotStartedAgain => ServiceCommand::DismissNotStartedAgain,
            Command::KeepContributing { relay: Some(name) } => {
                ServiceCommand::KeepContributingNamed { name }
            }
            Command::KeepContributing { relay: None } => ServiceCommand::KeepContributing,
            Command::Exit {
                finish_first,
                anyway,
            } => ServiceCommand::Exit {
                finish_first,
                anyway,
            },
            Command::JoinHive { hub, address, hive } => {
                ServiceCommand::JoinHive { hub, address, hive }
            }
            Command::AddRelay {
                name,
                role,
                model,
                effort,
                tool,
            } => ServiceCommand::AddRelay {
                name,
                role,
                model,
                effort,
                tool,
            },
            Command::EditRelay {
                name,
                role,
                model,
                effort,
                limits,
                copies,
            } => ServiceCommand::EditRelay {
                name,
                role,
                model,
                effort,
                limits,
                copies,
            },
            Command::RemoveRelay { name } => ServiceCommand::RemoveRelay { name },
            Command::SetReserve { percent } => ServiceCommand::UpdateSettings {
                quota_reserve_percent: Some(percent),
                start_at_login: None,
                skin: None,
            },
            Command::UpdateSettings {
                quota_reserve_percent,
                start_at_login,
                skin,
            } => ServiceCommand::UpdateSettings {
                quota_reserve_percent,
                start_at_login,
                skin,
            },
            Command::SetRole {
                role,
                relay: Some(name),
            } => ServiceCommand::SetRoleNamed { name, role },
            Command::SetRole { role, relay: None } => ServiceCommand::SetRole { role },
            Command::SetModel { hive, model, effort } => {
                ServiceCommand::SetModel { hive, model, effort }
            }
            Command::SetDefaultModel { model, effort } => {
                ServiceCommand::SetDefaultModel { model, effort }
            }
            Command::SetTool { hive, tool } => ServiceCommand::SetTool { hive, tool },
            Command::AcceptHttp { hive, address } => ServiceCommand::AcceptHttp { hive, address },
            Command::SetLimits { hive, limits } => ServiceCommand::SetLimits { hive, limits },
            Command::SetTaskLimit { tool, limit } => ServiceCommand::SetTaskLimit { tool, limit },
            Command::SetToolKey { tool, name, key, address } => {
                let key = crate::keys::EnteredKey { key, address };
                ServiceCommand::SetToolKey { tool, name, key }
            }
            Command::RemoveToolKey { tool, name } => ServiceCommand::RemoveToolKey { tool, name },
            Command::SetToolAddress { tool, address } => {
                ServiceCommand::SetToolAddress { tool, address }
            }
            Command::GiveConsent { statement } => ServiceCommand::GiveConsent { statement },
            Command::UpdateSetup { checks } => ServiceCommand::UpdateSetup { checks },
            Command::StartSignIn { which } => match which {
                crate::protocol::SignInType::Github => ServiceCommand::UpdateSettings {
                    quota_reserve_percent: None,
                    start_at_login: None,
                    skin: None,
                }, // handled separately
                crate::protocol::SignInType::Claude => ServiceCommand::UpdateSettings {
                    quota_reserve_percent: None,
                    start_at_login: None,
                    skin: None,
                }, // handled separately
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ServiceCommand;

    #[test]
    fn name_is_the_variant_and_never_the_payload() {
        let hello = ServiceCommand::Hello { version: 1, token: "secret-value".into() };
        assert_eq!(hello.name(), "Hello");
        assert_eq!(ServiceCommand::Start.name(), "Start");
        let add = ServiceCommand::AddRelay {
            name: "second".into(),
            role: None,
            model: "m".into(),
            effort: "e".into(),
            tool: None,
        };
        assert_eq!(add.name(), "AddRelay");
    }
}
