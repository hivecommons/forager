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
        use rand::Rng;
        let mut bytes = [0u8; 32];
        rand::rng().fill_bytes(&mut bytes);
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
    /// Start contributing to the joined hive. `relay` names a named relay
    /// to start instead of the hive's own; an older window sends none.
    Start {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        relay: Option<String>,
    },
    /// Start the relays again that ran until the service or the computer was
    /// restarted.
    ResumeLending,
    /// Pause the current task. `relay` names the relay to pause; without
    /// one it is the joined hive's own.
    Pause {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        relay: Option<String>,
    },
    /// Resume a paused task. `relay` names the relay to resume; without one
    /// it is the joined hive's own.
    Resume {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        relay: Option<String>,
    },
    /// No new tasks: finish current, take nothing new. `relay` names the
    /// relay to hold; without one it is the joined hive's own.
    NoNewTasks {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        relay: Option<String>,
    },
    /// Turn "no new tasks" off again. `relay` names the relay to release;
    /// without one it is the joined hive's own.
    AllowNewTasks {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        relay: Option<String>,
    },
    /// Quit the service, or — with `relay` naming one — stop that relay
    /// alone and keep the service running.
    Quit {
        finish_first: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        relay: Option<String>,
    },
    /// Take the relay `relay`, which ended by itself, off the list of those
    /// that need the contributor. hivectl keeps it saved.
    Dismiss { relay: String },
    /// Offer the relays in `not_started_again` no more.
    DismissNotStartedAgain,
    /// Take back a `Quit` or an `Exit` that waits for its task: every relay
    /// it drained takes tasks again, or with `relay` that relay alone.
    KeepContributing {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        relay: Option<String>,
    },
    /// End Forager: stop every relay, then end the service, which tells its
    /// windows with [`Event::Exiting`]. With `finish_first` a running task is
    /// finished before. A relay that cannot be stopped refuses the exit,
    /// unless `anyway` is set.
    Exit {
        finish_first: bool,
        #[serde(default)]
        anyway: bool,
    },
    /// Join a hive on a hub, or one at its own address. `address` is the
    /// hive's own address, typed for a hive that is not on a hub or picked
    /// from the hub's list; an older window does not send it. An address
    /// without encryption is refused until [`Command::AcceptHttp`] has
    /// accepted it for that hive.
    JoinHive {
        hub: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        address: Option<String>,
        hive: String,
    },
    /// Accept that the connection to `hive` at `address`, an `http://` or
    /// `ws://` address, is not encrypted. Without it, joining and starting
    /// such a hive is refused. Another address of the hive needs it again.
    AcceptHttp { hive: String, address: String },
    /// Save a second, named relay for the joined hive (hivectl `hives add
    /// <hive> --relay <name>`), with its own role. Start it afterwards with
    /// `Start` naming it. hivectl saves the model and effort with the
    /// relay; with neither (an older window sends none) the relay gets the
    /// ones saved for the joined hive's own.
    AddRelay {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        role: Option<String>,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        model: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        effort: String,
        /// The AI tool the relay runs, one of [`crate::tools::TOOLS`]; without
        /// one, the tool Forager lends.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tool: Option<String>,
    },
    /// Save all that can be changed of the relay `name`, used from its next
    /// start: the joined hive's own, or a named one saved for it. An empty
    /// model and effort follow the defaults for the hive's own relay, and
    /// leave a named one what hivectl has saved. A limit that is left out
    /// follows the defaults, or the hive. `copies` is how many of the relay
    /// run at once, and is changed at once; without it the number stays.
    EditRelay {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        role: Option<String>,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        model: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        effort: String,
        #[serde(default)]
        limits: crate::settings::RelayLimits,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        copies: Option<u32>,
    },
    /// Remove the relay saved as `name`, stopping it first if Forager runs it.
    RemoveRelay { name: String },
    /// Set quota reserve percentage. An older window's only way of changing
    /// the settings; a newer one sends [`Command::UpdateSettings`].
    SetReserve { percent: u8 },
    /// Change the settings the service saves: the quota reserve percentage,
    /// whether Forager starts at login, and the skin it wears, one that
    /// [`crate::skin::is_choice`] takes. Each may be left out. The
    /// service is the only writer of the settings file — it caches the file
    /// at its start and writes the whole of it back on every change — so a
    /// window asks over the socket rather than writing the file itself,
    /// whose read-modify-write one of the two writes would lose.
    UpdateSettings {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        quota_reserve_percent: Option<u8>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        start_at_login: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        skin: Option<String>,
    },
    /// Set the agent role a relay asks its hive for the next time it
    /// starts; no role (or an empty one) goes back to general work.
    /// `relay` names the relay the role is for; without one it is the
    /// joined hive's own.
    SetRole {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        role: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        relay: Option<String>,
    },
    /// Save the model and effort the relay of `hive` is given the next
    /// time it starts. `hive` must be the joined hive. An empty model or
    /// effort is not chosen: the default then applies.
    SetModel {
        hive: String,
        model: String,
        effort: String,
    },
    /// Save the model and effort, for the default AI tool, of every hive that
    /// has none of its own. An empty one is not chosen.
    SetDefaultModel { model: String, effort: String },
    /// Choose the AI tool Forager lends to `hive`, one of
    /// [`crate::tools::TOOLS`], or an empty one for the default; without a
    /// `hive`, the default itself. `hive` must be the joined hive. Refused
    /// while any relay runs, when that would change the joined hive's tool.
    SetTool {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hive: Option<String>,
        tool: String,
    },
    /// Set how much of this computer the container of a relay for `hive` may
    /// use, from its next start; without a `hive`, for every hive that has no
    /// limits of its own. A limit that is left out is not set: the default, or
    /// else hivectl's own, then applies. `hive` must be the joined hive.
    SetLimits {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hive: Option<String>,
        limits: crate::settings::RelayLimits,
    },
    /// After how many new tasks a relay of `tool` ends, 0 for no limit. Only
    /// for a tool whose usage hive cannot read. A running relay keeps its own.
    SetTaskLimit { tool: String, limit: u32 },
    /// Keep an API key for an AI tool in the desktop's password store, as the
    /// variable `name`, one of [`crate::keys::KEY_NAMES`]. A relay started
    /// afterwards is given it. `address` is the one of the server the key was
    /// entered for, empty for none: when another server's is saved by then, the
    /// key is refused. A window from before this was asked does not say it.
    SetToolKey {
        tool: String,
        name: String,
        key: crate::keys::Secret,
        #[serde(default)]
        address: Option<String>,
    },
    /// Forget the API key kept for an AI tool as the variable `name`.
    RemoveToolKey { tool: String, name: String },
    /// Save the address of the contributor's own server for an AI tool, or
    /// forget it when it is empty. A relay started afterwards uses it.
    SetToolAddress { tool: String, address: String },
    /// Agree to the consent statement with this number, for every hive and AI
    /// tool. Refused when the service has another statement.
    GiveConsent { statement: u32 },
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
    /// The service is ending because the contributor quit Forager. Nothing
    /// follows it. The window ends too and must not start the service again.
    Exiting,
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
            consent_given_at: None,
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
            tool: crate::join::DEFAULT_TOOL.into(),
            tool_keys: Default::default(),
            tool_addresses: Default::default(),
            relay_tools: Default::default(),
            quota_reserve_percent: None,
            task_limit: None,
            openrouter_credit: None,
            skin: None,
            update_check_failing: false,
            update_check_last_ok: None,
            relays: Vec::new(),
            http_unaccepted: false,
            http_accepted: Default::default(),
            after_task: None,
            starting: None,
            relay_roles: Default::default(),
            ended: Default::default(),
            relay_limits: Default::default(),
            started_limits: Default::default(),
            relay_copies: Default::default(),
            copies_short: Default::default(),
            not_started_again: Vec::new(),
            default_model: Default::default(),
            hive_model: Default::default(),
            default_limits: Default::default(),
            hive_limits: Default::default(),
            hold_deadline: None,
            hive_tool: None,
            hive_tools: Default::default(),
            defaults: None,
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
        let cmd = Command::Pause { relay: None };
        let line = cmd.to_line().unwrap();
        let parsed = Command::from_line(&line).unwrap();
        assert_eq!(cmd, parsed);
    }

    #[test]
    fn command_start_and_allow_new_tasks_roundtrip() {
        for cmd in [
            Command::Start { relay: None },
            Command::AllowNewTasks { relay: None },
        ] {
            let line = cmd.to_line().unwrap();
            assert_eq!(Command::from_line(&line).unwrap(), cmd);
        }
    }

    #[test]
    fn command_set_role_roundtrip() {
        for role in [Some("reviewer".to_string()), None] {
            let cmd = Command::SetRole { role, relay: None };
            let line = cmd.to_line().unwrap();
            assert_eq!(Command::from_line(&line).unwrap(), cmd);
        }
        assert_eq!(
            Command::from_line(r#"{"type":"SetRole"}"#).unwrap(),
            Command::SetRole {
                role: None,
                relay: None
            }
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

    /// The settings change carries either half, both or none: a window asks
    /// for the start-at-login choice alone, as the desktop's autostart
    /// control does, and an empty one changes nothing.
    #[test]
    fn command_update_settings_roundtrip() {
        for cmd in [
            Command::UpdateSettings {
                quota_reserve_percent: Some(30),
                start_at_login: Some(true),
                skin: None,
            },
            Command::UpdateSettings {
                quota_reserve_percent: None,
                start_at_login: Some(false),
                skin: None,
            },
            Command::UpdateSettings {
                quota_reserve_percent: Some(45),
                start_at_login: None,
                skin: None,
            },
            Command::UpdateSettings {
                quota_reserve_percent: None,
                start_at_login: None,
                skin: None,
            },
        ] {
            let line = cmd.to_line().unwrap();
            assert_eq!(Command::from_line(&line).unwrap(), cmd, "{line}");
        }
        // The choice alone, as the window sends it, and nothing at all.
        assert_eq!(
            Command::from_line(r#"{"type":"UpdateSettings","start_at_login":true}"#).unwrap(),
            Command::UpdateSettings {
                quota_reserve_percent: None,
                start_at_login: Some(true),
                skin: None,
            }
        );
        assert_eq!(
            Command::from_line(r#"{"type":"UpdateSettings"}"#).unwrap(),
            Command::UpdateSettings {
                quota_reserve_percent: None,
                start_at_login: None,
                skin: None,
            }
        );
    }

    #[test]
    fn command_quit_roundtrip() {
        let cmd = Command::Quit {
            finish_first: true,
            relay: None,
        };
        let line = cmd.to_line().unwrap();
        let parsed = Command::from_line(&line).unwrap();
        assert_eq!(cmd, parsed);
    }

    /// The commands that name a relay keep their wire shape: an older
    /// window's line, with no `relay`, reads as the hive's own relay, and a
    /// line naming one round-trips.
    #[test]
    fn commands_name_the_relay_they_act_on() {
        let named = [
            Command::Start {
                relay: Some("bees-review".to_string()),
            },
            Command::Pause {
                relay: Some("bees-review".to_string()),
            },
            Command::Resume {
                relay: Some("bees-review".to_string()),
            },
            Command::NoNewTasks {
                relay: Some("bees-review".to_string()),
            },
            Command::AllowNewTasks {
                relay: Some("bees-review".to_string()),
            },
            Command::Quit {
                finish_first: true,
                relay: Some("bees-review".to_string()),
            },
            Command::SetRole {
                role: Some("reviewer".to_string()),
                relay: Some("bees-review".to_string()),
            },
        ];
        for cmd in named {
            let line = cmd.to_line().unwrap();
            assert_eq!(Command::from_line(&line).unwrap(), cmd, "{line}");
        }
        // The lines an older window sends read as before.
        for (line, expected) in [
            (
                r#"{"type":"Start"}"#,
                Command::Start {
                    relay: None,
                },
            ),
            (
                r#"{"type":"Pause"}"#,
                Command::Pause {
                    relay: None,
                },
            ),
            (
                r#"{"type":"NoNewTasks"}"#,
                Command::NoNewTasks {
                    relay: None,
                },
            ),
            (
                r#"{"type":"Quit","finish_first":false}"#,
                Command::Quit {
                    finish_first: false,
                    relay: None,
                },
            ),
        ] {
            assert_eq!(Command::from_line(line).unwrap(), expected, "{line}");
        }
    }

    #[test]
    fn command_add_and_remove_relay_roundtrip() {
        let cmd = Command::AddRelay {
            name: "bees-review".to_string(),
            role: Some("reviewer".to_string()),
            model: "claude-opus-5-5".to_string(),
            effort: "high".to_string(),
            tool: Some("claude".to_string()),
        };
        let line = cmd.to_line().unwrap();
        assert_eq!(Command::from_line(&line).unwrap(), cmd);
        assert_eq!(
            Command::from_line(r#"{"type":"AddRelay","name":"bees-review"}"#).unwrap(),
            Command::AddRelay {
                name: "bees-review".to_string(),
                role: None,
                model: String::new(),
                effort: String::new(),
                tool: None,
            }
        );
        let cmd = Command::RemoveRelay {
            name: "bees-review".to_string(),
        };
        let line = cmd.to_line().unwrap();
        assert_eq!(Command::from_line(&line).unwrap(), cmd);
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
