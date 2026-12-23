//! Versioned local protocol over a Unix socket: newline-delimited JSON.

use crate::state::{ForagerState, SetupPrerequisites};
use serde::{Deserialize, Serialize};

/// Current protocol version. Increment on breaking changes.
pub const PROTOCOL_VERSION: u32 = 2;

/// Authentication token for the local socket connection.
/// Generated once per service start and stored in a 0600 file.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AuthToken(pub String);

impl AuthToken {
    pub fn new() -> Self {
        use rand::RngCore;
        let mut bytes = [0u8; 32];
        rand::rngs::OsRng.fill_bytes(&mut bytes);
        Self(hex::encode(bytes))
    }

    pub fn verify(&self, provided: &str) -> bool {
        self.0 == provided
    }
}

impl Default for AuthToken {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Display for AuthToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Minimum compatible protocol version.
pub const MIN_PROTOCOL_VERSION: u32 = 2;

/// Commands from window to service.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "PascalCase")]
pub enum Command {
    /// First message: hello with version and auth token.
    Hello { version: u32, token: String },
    /// Start contributing to the joined hive.
    Start,
    /// Pause the current task.
    Pause,
    /// Resume a paused task.
    Resume,
    /// No new tasks: finish current, take nothing new.
    NoNewTasks,
    /// Turn "no new tasks" off again.
    AllowNewTasks,
    /// Quit the service.
    Quit { finish_first: bool },
    /// Join a hive on a hub. `address` is the hive's own address when the
    /// hive was picked from the hub's list; an older window does not send it.
    JoinHive {
        hub: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        address: Option<String>,
        hive: String,
    },
    /// Set quota reserve percentage.
    SetReserve { percent: u8 },
    /// Set the agent role the joined hive's relay asks for the next time
    /// it starts; no role (or an empty one) goes back to general work.
    SetRole {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        role: Option<String>,
    },
    /// Save the model and effort the relay of `hive` is given the next
    /// time it starts. `hive` must be the joined hive. An empty model with
    /// an empty effort forgets the saved choice.
    SetModel {
        hive: String,
        model: String,
        effort: String,
    },
    /// Give consent for a hive and tool.
    GiveConsent { hive: String, tool: String },
    /// Report the latest host and sign-in checks. Consent is recorded separately.
    UpdateSetup { checks: SetupPrerequisites },
    /// Start sign-in flow for GitHub or AI tool.
    StartSignIn { which: SignInType },
}

/// Which sign-in to start.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SignInType {
    Github,
    Claude,
}

/// Events from service to window.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "PascalCase")]
pub enum Event {
    /// Unsolicited state update for connected observers.
    State(ForagerState),
    /// Terminal success for Hello or a command, sent only to its requester.
    Reply(ForagerState),
    /// Human-readable notice (e.g., task handed back).
    Notice { reason: String },
    /// Terminal failure for Hello or a command, sent only to its requester.
    Error { code: String, text: String },
    /// Protocol version mismatch.
    VersionMismatch { min_version: u32, max_version: u32 },
}

/// Extension trait for Command serialization.
pub trait CommandExt {
    fn to_line(&self) -> Result<String, serde_json::Error>;
    fn from_line(line: &str) -> Result<Self, serde_json::Error>
    where
        Self: Sized;
}

impl CommandExt for Command {
    fn to_line(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(self).map(|s| s + "\n")
    }

    fn from_line(line: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(line.trim())
    }
}

/// Extension trait for Event serialization.
pub trait EventExt {
    fn to_line(&self) -> Result<String, serde_json::Error>;
    fn from_line(line: &str) -> Result<Self, serde_json::Error>
    where
        Self: Sized;
}

impl EventExt for Event {
    fn to_line(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(self).map(|s| s + "\n")
    }

    fn from_line(line: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(line.trim())
    }
}

/// Check if two protocol versions are compatible.
pub fn versions_compatible(client_version: u32, server_version: u32) -> bool {
    client_version >= MIN_PROTOCOL_VERSION
        && server_version >= MIN_PROTOCOL_VERSION
        && client_version <= server_version
}

/// Create a version mismatch error event.
pub fn version_mismatch_event(_client_version: u32) -> Event {
    Event::VersionMismatch {
        min_version: MIN_PROTOCOL_VERSION,
        max_version: PROTOCOL_VERSION,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{Capabilities, CheckResult, Mode, SetupChecks};

    fn minimal_state() -> ForagerState {
        ForagerState {
            protocol: PROTOCOL_VERSION,
            mode: Mode::Idle,
            hive: None,
            relay: None,
            task: None,
            reason: None,
            quota: None,
            update_available: None,
            known_bad: None,
            relay_role: None,
            relay_model: None,
            update_check_failing: false,
            update_check_last_ok: None,
            hold_deadline: None,
            setup: SetupChecks {
                prerequisites: SetupPrerequisites {
                    container_runtime: CheckResult::Ok,
                    hivectl: CheckResult::Ok,
                    github_signin: CheckResult::Ok,
                    claude_signin: CheckResult::Ok,
                },
                consent: CheckResult::Ok,
            },
            capabilities: Capabilities::default(),
        }
    }

    #[test]
    fn command_hello_roundtrip() {
        let cmd = Command::Hello {
            version: PROTOCOL_VERSION,
            token: "test-token".to_string(),
        };
        let line = cmd.to_line().unwrap();
        let parsed = Command::from_line(&line).unwrap();
        assert_eq!(cmd, parsed);
    }

    #[test]
    fn command_pause_roundtrip() {
        let cmd = Command::Pause;
        let line = cmd.to_line().unwrap();
        let parsed = Command::from_line(&line).unwrap();
        assert_eq!(cmd, parsed);
    }

    #[test]
    fn command_start_and_allow_new_tasks_roundtrip() {
        for cmd in [Command::Start, Command::AllowNewTasks] {
            let line = cmd.to_line().unwrap();
            assert_eq!(Command::from_line(&line).unwrap(), cmd);
        }
    }

    #[test]
    fn command_set_role_roundtrip() {
        for role in [Some("reviewer".to_string()), None] {
            let cmd = Command::SetRole { role };
            let line = cmd.to_line().unwrap();
            assert_eq!(Command::from_line(&line).unwrap(), cmd);
        }
        assert_eq!(
            Command::from_line(r#"{"type":"SetRole"}"#).unwrap(),
            Command::SetRole { role: None }
        );
    }

    /// The command names the hive, the model and the effort, all three as
    /// plain text.
    #[test]
    fn command_set_model_roundtrip() {
        let cmd = Command::SetModel {
            hive: "test-hive".to_string(),
            model: "claude-opus-5-5".to_string(),
            effort: "high".to_string(),
        };
        let line = cmd.to_line().unwrap();
        assert_eq!(
            line.trim(),
            r#"{"type":"SetModel","hive":"test-hive","model":"claude-opus-5-5","effort":"high"}"#
        );
        assert_eq!(Command::from_line(&line).unwrap(), cmd);
    }

    #[test]
    fn command_quit_roundtrip() {
        let cmd = Command::Quit { finish_first: true };
        let line = cmd.to_line().unwrap();
        let parsed = Command::from_line(&line).unwrap();
        assert_eq!(cmd, parsed);
    }

    #[test]
    fn event_state_roundtrip() {
        let evt = Event::State(minimal_state());
        let line = evt.to_line().unwrap();
        let parsed = Event::from_line(&line).unwrap();
        assert_eq!(evt, parsed);
    }

    #[test]
    fn event_notice_roundtrip() {
        let evt = Event::Notice {
            reason: "Task handed back".to_string(),
        };
        let line = evt.to_line().unwrap();
        let parsed = Event::from_line(&line).unwrap();
        assert_eq!(evt, parsed);
    }

    #[test]
    fn event_error_roundtrip() {
        let evt = Event::Error {
            code: "SETUP_INCOMPLETE".to_string(),
            text: "Container runtime missing".to_string(),
        };
        let line = evt.to_line().unwrap();
        let parsed = Event::from_line(&line).unwrap();
        assert_eq!(evt, parsed);
    }

    #[test]
    fn versions_compatible_same() {
        assert!(versions_compatible(2, 2));
    }

    #[test]
    fn versions_compatible_client_older() {
        assert!(versions_compatible(2, 3));
    }

    #[test]
    fn versions_incompatible_client_newer() {
        assert!(!versions_compatible(3, 2));
    }

    #[test]
    fn versions_incompatible_below_min() {
        assert!(!versions_compatible(1, 2));
    }

    #[test]
    fn protocol_version_constant() {
        assert_eq!(PROTOCOL_VERSION, 2);
        assert_eq!(MIN_PROTOCOL_VERSION, 2);
    }
}
