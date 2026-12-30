//! Stable reason codes with plain-language text and optional actions.

use serde::{Deserialize, Serialize};
use std::borrow::Cow;

/// A stable code plus plain-language text and an optional action.
/// Every idle cause in the spec has exactly one reason code.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "PascalCase")]
pub enum Reason {
    /// User explicitly paused.
    Paused { action: String },
    /// No work available from the hive.
    NoWork { action: String },
    /// A pause lasted too long, so the paused task was handed back to the
    /// hive before its hold ran out.
    HandedBack { action: String },
    /// agy is not signed in. The relay runs and takes no task, so the
    /// contributor can sign in inside its container.
    AgyNotSignedIn { action: String },
    /// agy's usage has not been read yet. Nobody has to do anything.
    FirstReadingAwaited { action: String },
    /// agy's usage was read, but nothing in it is about the relay's model.
    ModelUsageUnreadable { action: String },
    /// Quota reserve reached; waiting for reset.
    QuotaReserveReached { action: String },
    /// The relay spent as much money as the monthly cap set for it in hivectl.
    SpendingCapReached { action: String },
    /// Quota cannot be measured; not starting work.
    QuotaUnmeasurable { action: String },
    /// agy is not signed in, or its usage has not been read yet. hivectl
    /// did not tell which. The relay runs and takes no task, so the
    /// contributor can sign in inside its container.
    AgySignInNeeded { action: String },
    /// The AI tool has to be signed in to on this computer first.
    ToolSignInNeeded { action: String },
    /// The server of the AI tool refused the API key saved in Preferences, or
    /// asks for one and none is saved.
    ToolKeyRefused { action: String },
    /// Nothing is left of the credit limit of the OpenRouter key, so no new
    /// relay starts.
    KeyLimitReached { action: String },
    /// The relay took as many new tasks as it was started with. It works on
    /// its own pull requests until it ends by itself, or it has ended.
    TasksTaken {
        /// The limit it was started with. The count hivectl reports may still
        /// be one less while the last task runs.
        #[serde(rename = "tasks")]
        limit: u32,
        action: String,
    },
    /// Login expired (GitHub or AI tool).
    LoginExpired { which: LoginType, action: String },
    /// Model not accepted by the hive.
    ModelNotAccepted { action: String },
    /// Hive version below minimum.
    HiveTooOld { action: String },
    /// Optional feature missing on hive.
    FeatureMissing { what: String, action: String },
    /// Container runtime not available.
    RuntimeMissing { action: String },
    /// The contributor has not agreed to the consent statement.
    ConsentNeeded { action: String },
    /// Setup incomplete (hivectl, sign-in, etc.).
    SetupIncomplete { action: String },
    /// The hive could not be reached or gave an unreadable answer; retry.
    HiveUnreachable { action: String },
    /// The relay's status could not be read for a while, so what the window
    /// shows may be stale.
    RelayStatusUnreadable { action: String },
    /// The relay is no longer running although Forager did not stop it.
    RelayStopped { action: String },
    /// Forager could not stop the relay, which may still take work.
    RelayStopFailed { action: String },
    /// Forager's own check on the relay crashed, so what the window shows
    /// may be stale. The relay stays supervised; the display recovers once a
    /// check succeeds again.
    RelaySupervisionCrashed { action: String },
    /// `hivectl relay start` failed; the action is what hivectl said.
    RelayStartFailed { action: String },
    /// The hive refused the agent role the relay asked for; the action
    /// says why and what to ask the hive's owner for.
    RoleRefused { role: String, action: String },
    /// The service started again (reboot, logout, crash) and found the hive
    /// joined and the consent recorded, so lending stopped only because of
    /// the restart. One action resumes it; work is not auto-started.
    LendingPausedAfterRestart {
        action: String,
        /// More than one relay ran until then.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        several: bool,
    },
    /// Newer Forager version available.
    UpdateAvailable { action: String },
}

/// Why a hive refused the agent role a relay asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoleRefusal {
    /// The hive does not let contributors' relays take this role.
    NotAllowed,
    /// The hive allows the role, but this login holds no grant for it.
    NoGrant,
    /// This login already runs as many relays in the role as its grant
    /// allows.
    RunnerCap,
    /// The contributor's trust level on the hive is below the role's floor.
    TrustTooLow,
    /// The hive has no such role, or has it switched off.
    UnknownRole,
}

/// Which login has expired.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum LoginType {
    Github,
    Claude,
}

impl Reason {
    /// Get the stable code for this reason (used in tests and protocol).
    pub fn code(&self) -> &'static str {
        match self {
            Reason::Paused { .. } => "PAUSED",
            Reason::NoWork { .. } => "NO_WORK",
            Reason::HandedBack { .. } => "HANDED_BACK",
            Reason::AgyNotSignedIn { .. } => "AGY_NOT_SIGNED_IN",
            Reason::FirstReadingAwaited { .. } => "FIRST_READING_AWAITED",
            Reason::ModelUsageUnreadable { .. } => "MODEL_USAGE_UNREADABLE",
            Reason::QuotaReserveReached { .. } => "QUOTA_RESERVE_REACHED",
            Reason::SpendingCapReached { .. } => "SPENDING_CAP_REACHED",
            Reason::QuotaUnmeasurable { .. } => "QUOTA_UNMEASURABLE",
            Reason::AgySignInNeeded { .. } => "AGY_SIGN_IN_NEEDED",
            Reason::ToolSignInNeeded { .. } => "TOOL_SIGN_IN_NEEDED",
            Reason::ToolKeyRefused { .. } => "TOOL_KEY_REFUSED",
            Reason::KeyLimitReached { .. } => "KEY_LIMIT_REACHED",
            Reason::TasksTaken { .. } => "TASKS_TAKEN",
            Reason::LoginExpired { .. } => "LOGIN_EXPIRED",
            Reason::ModelNotAccepted { .. } => "MODEL_NOT_ACCEPTED",
            Reason::HiveTooOld { .. } => "HIVE_TOO_OLD",
            Reason::FeatureMissing { .. } => "FEATURE_MISSING",
            Reason::RuntimeMissing { .. } => "RUNTIME_MISSING",
            Reason::ConsentNeeded { .. } => "CONSENT_NEEDED",
            Reason::SetupIncomplete { .. } => "SETUP_INCOMPLETE",
            Reason::HiveUnreachable { .. } => "HIVE_UNREACHABLE",
            Reason::RelayStatusUnreadable { .. } => "RELAY_STATUS_UNREADABLE",
            Reason::RelayStopped { .. } => "RELAY_STOPPED",
            Reason::RelayStopFailed { .. } => "RELAY_STOP_FAILED",
            Reason::RelaySupervisionCrashed { .. } => "RELAY_SUPERVISION_CRASHED",
            Reason::RelayStartFailed { .. } => "RELAY_START_FAILED",
            Reason::RoleRefused { .. } => "ROLE_REFUSED",
            Reason::LendingPausedAfterRestart { .. } => "LENDING_PAUSED_AFTER_RESTART",
            Reason::UpdateAvailable { .. } => "UPDATE_AVAILABLE",
        }
    }

    /// Get the plain-language text for display and screen readers.
    pub fn text(&self) -> Cow<'static, str> {
        let text = match self {
            Reason::TasksTaken { limit: 1, .. } => "Took its 1 new task",
            // The only text that is not fixed.
            Reason::TasksTaken { limit, .. } => {
                return Cow::Owned(format!("Took its {limit} new tasks"));
            }
            Reason::Paused { .. } => "Paused by you",
            Reason::NoWork { .. } => "No work available from the hive",
            Reason::HandedBack { .. } => "Paused too long; the task was handed back to the hive",
            Reason::AgyNotSignedIn { .. } => "agy is not signed in",
            Reason::FirstReadingAwaited { .. } => {
                "Waiting for agy's first usage reading, which can take about six minutes"
            }
            Reason::ModelUsageUnreadable { .. } => {
                "Forager cannot read how much of this model's usage is left, so the relay takes no tasks"
            }
            Reason::QuotaReserveReached { .. } => "Quota reserve reached; waiting for reset",
            Reason::SpendingCapReached { .. } => "The relay reached its monthly spending cap",
            Reason::QuotaUnmeasurable { .. } => "Cannot measure quota; not starting work",
            Reason::AgySignInNeeded { .. } => "Waiting for agy: its sign-in, or its first usage reading",
            Reason::ToolSignInNeeded { .. } => "The AI tool is not signed in",
            Reason::ToolKeyRefused { .. } => "The AI server refused the API key",
            Reason::KeyLimitReached { .. } => "The OpenRouter key has nothing left of its limit",
            Reason::LoginExpired { which, .. } => match which {
                LoginType::Github => "GitHub login expired",
                LoginType::Claude => "Claude Code login expired",
            },
            Reason::ModelNotAccepted { .. } => "Chosen model not accepted by this hive",
            Reason::HiveTooOld { .. } => "Hive version too old for Forager",
            Reason::FeatureMissing { what, .. } => match what.as_str() {
                "relay_control" => "This hivectl cannot start or control relays yet",
                "relay_pause" => "This hivectl cannot pause a running relay yet",
                "paused_state" => "Hive cannot hold paused tasks; long pauses will hand back early",
                "hand_back" => "Hive cannot hand back tasks immediately; will wait for lease expiry",
                "login_hold" => "Hive does not report expired logins; may not notify promptly",
                "quota_hold" => "Hive admits tools with unmeasurable quota; Forager will not use them",
                "hub_descriptions" => "Hub does not provide hive descriptions",
                _ => "Hive is missing an optional feature",
            },
            Reason::RuntimeMissing { .. } => "Container runtime (Podman or Docker) not found",
            Reason::ConsentNeeded { .. } => "Consent required before starting work",
            Reason::SetupIncomplete { .. } => "Setup incomplete; see checklist",
            Reason::HiveUnreachable { .. } => "Could not reach the hive",
            Reason::RelayStatusUnreadable { .. } => {
                "Cannot read the relay's status; the display may be stale"
            }
            Reason::RelayStopped { .. } => "The relay stopped",
            Reason::RelayStopFailed { .. } => {
                "The relay could not be stopped; it may still take work"
            }
            Reason::RelaySupervisionCrashed { .. } => {
                "Checking the relay crashed; the display may be stale"
            }
            Reason::RelayStartFailed { .. } => "The relay could not be started",
            Reason::RoleRefused { .. } => "The hive refused this relay's agent role",
            Reason::LendingPausedAfterRestart { several: true, .. } => {
                "Your relays have not started again"
            }
            Reason::LendingPausedAfterRestart { .. } => "Your relay has not started again",
            Reason::UpdateAvailable { .. } => "A newer Forager version is available",
        };
        Cow::Borrowed(text)
    }

    /// Get the suggested action for the user, if any.
    pub fn action(&self) -> Option<&str> {
        match self {
            Reason::Paused { action } => Some(action),
            Reason::NoWork { action } => Some(action),
            Reason::HandedBack { action } => Some(action),
            Reason::AgyNotSignedIn { action } => Some(action),
            Reason::FirstReadingAwaited { action } => Some(action),
            Reason::ModelUsageUnreadable { action } => Some(action),
            Reason::QuotaReserveReached { action } => Some(action),
            Reason::SpendingCapReached { action } => Some(action),
            Reason::QuotaUnmeasurable { action } => Some(action),
            Reason::AgySignInNeeded { action } => Some(action),
            Reason::ToolSignInNeeded { action } => Some(action),
            Reason::ToolKeyRefused { action } => Some(action),
            Reason::KeyLimitReached { action } => Some(action),
            Reason::TasksTaken { action, .. } => Some(action),
            Reason::LoginExpired { action, .. } => Some(action),
            Reason::ModelNotAccepted { action } => Some(action),
            Reason::HiveTooOld { action } => Some(action),
            Reason::FeatureMissing { action, .. } => Some(action),
            Reason::RuntimeMissing { action } => Some(action),
            Reason::ConsentNeeded { action } => Some(action),
            Reason::SetupIncomplete { action } => Some(action),
            Reason::HiveUnreachable { action } => Some(action),
            Reason::RelayStatusUnreadable { action } => Some(action),
            Reason::RelayStopped { action } => Some(action),
            Reason::RelayStopFailed { action } => Some(action),
            Reason::RelaySupervisionCrashed { action } => Some(action),
            Reason::RelayStartFailed { action } => Some(action),
            Reason::RoleRefused { action, .. } => Some(action),
            Reason::LendingPausedAfterRestart { action, .. } => Some(action),
            Reason::UpdateAvailable { action } => Some(action),
        }
    }

    /// Create a Paused reason with default action.
    pub fn paused() -> Self {
        Reason::Paused {
            action: "Click Resume to continue".to_string(),
        }
    }

    /// Create a NoWork reason with default action.
    pub fn no_work() -> Self {
        Reason::NoWork {
            action: "Wait for work to become available".to_string(),
        }
    }

    /// Create a HandedBack reason with default action.
    pub fn handed_back() -> Self {
        Reason::HandedBack {
            action: "Click Start to take a new task".to_string(),
        }
    }

    /// Create an AgyNotSignedIn reason with default action.
    pub fn agy_not_signed_in() -> Self {
        Reason::AgyNotSignedIn {
            action: "Follow the steps on the Status page".to_string(),
        }
    }

    /// Create a FirstReadingAwaited reason with default action.
    pub fn first_reading_awaited() -> Self {
        Reason::FirstReadingAwaited {
            action: "There is nothing to do".to_string(),
        }
    }

    /// Create a ModelUsageUnreadable reason with default action.
    pub fn model_usage_unreadable() -> Self {
        Reason::ModelUsageUnreadable {
            action: "Choose a Gemini model for this relay".to_string(),
        }
    }

    /// Create a QuotaReserveReached reason with default action.
    pub fn quota_reserve_reached() -> Self {
        Reason::QuotaReserveReached {
            action: "Work will resume after your quota resets".to_string(),
        }
    }

    /// Create a SpendingCapReached reason with default action. A relay keeps
    /// the cap it was started with.
    pub fn spending_cap_reached() -> Self {
        Reason::SpendingCapReached {
            action: "It takes new tasks again next month. To go on now, raise the cap with hivectl, then stop the relay and start it again".to_string(),
        }
    }

    /// Create a QuotaUnmeasurable reason with default action.
    pub fn quota_unmeasurable() -> Self {
        Reason::QuotaUnmeasurable {
            action: "Use an AI tool with measurable quota, or check your subscription".to_string(),
        }
    }

    /// [`Self::quota_unmeasurable`] for a Claude Code relay whose usage reading
    /// failed. Only Claude Code on this computer renews the sign-in that such a
    /// relay has; a failed connection has the same cause.
    pub fn claude_reading_failed() -> Self {
        Reason::QuotaUnmeasurable {
            action: "Claude Code's sign-in may have run out. Start claude once on this computer; Forager then goes on by itself".to_string(),
        }
    }

    /// Create an AgySignInNeeded reason with default action.
    pub fn agy_sign_in_needed() -> Self {
        Reason::AgySignInNeeded {
            action: "Follow the steps on the Status page".to_string(),
        }
    }

    /// Create a ToolSignInNeeded reason for a tool that `command` signs in to.
    pub fn tool_sign_in_needed(command: &str) -> Self {
        Reason::ToolSignInNeeded {
            action: format!("Run {command} in a terminal, then start again"),
        }
    }

    /// Create a ToolKeyRefused reason with default action. A relay keeps the
    /// key it was started with, so a new one needs a new start.
    pub fn tool_key_refused() -> Self {
        Reason::ToolKeyRefused {
            action: "Enter a working one in Preferences, then stop the relay and start it again"
                .to_string(),
        }
    }

    /// Create a KeyLimitReached reason with default action.
    pub fn key_limit_reached() -> Self {
        Reason::KeyLimitReached {
            action: "Raise the key's limit at openrouter.ai or save another key in Preferences, then start again"
                .to_string(),
        }
    }

    /// Create a TasksTaken reason for a relay that took all the new tasks
    /// its `limit` allows and still runs, or that has `ended`.
    pub fn tasks_taken(limit: u32, ended: bool) -> Self {
        let action = if ended {
            "Choose Start contributing to let a relay take more"
        } else {
            "It still works on its own pull requests, then ends by itself. For more tasks, stop it and start again"
        };
        Reason::TasksTaken {
            limit,
            action: action.to_string(),
        }
    }

    /// Create a LoginExpired reason with default action.
    pub fn login_expired(which: LoginType) -> Self {
        Reason::LoginExpired {
            which,
            action: match which {
                LoginType::Github => "Sign in to GitHub again from the app".to_string(),
                LoginType::Claude => "Sign in to Claude Code again from the app".to_string(),
            },
        }
    }

    /// Create a ModelNotAccepted reason with default action.
    pub fn model_not_accepted() -> Self {
        Reason::ModelNotAccepted {
            action: "Choose an accepted model from the hive's list".to_string(),
        }
    }

    /// Create a HiveTooOld reason with default action.
    pub fn hive_too_old() -> Self {
        Reason::HiveTooOld {
            action: "Ask the hive operator to upgrade, or choose a different hive".to_string(),
        }
    }

    /// Create a FeatureMissing reason with default action.
    pub fn feature_missing(what: &str) -> Self {
        Reason::FeatureMissing {
            what: what.to_string(),
            action: match what {
                "relay_control" => "Update hivectl to a release with relay control (hivecommons/hive#24535)".to_string(),
                "relay_pause" => {
                    "Update hivectl to a release with relay pause, or stop the relay instead"
                        .to_string()
                }
                "paused_state" => "Long pauses will hand the task back after ~25 minutes".to_string(),
                "hand_back" => "Tasks will be handed back when their lease expires".to_string(),
                "login_hold" => "Check manually if work has stopped due to expired login".to_string(),
                "quota_hold" => "Forager will not use tools with unmeasurable quota".to_string(),
                "hub_descriptions" => "Hive list will show names only".to_string(),
                _ => "Feature unavailable; some behaviour may differ".to_string(),
            },
        }
    }

    /// Create a RuntimeMissing reason with default action.
    pub fn runtime_missing() -> Self {
        Reason::RuntimeMissing {
            action: "Install Podman or Docker and restart Forager".to_string(),
        }
    }

    /// Create a ConsentNeeded reason with default action.
    pub fn consent_needed() -> Self {
        Reason::ConsentNeeded {
            action: "Review and confirm the consent statement".to_string(),
        }
    }

    /// Create a SetupIncomplete reason with default action.
    pub fn setup_incomplete() -> Self {
        Reason::SetupIncomplete {
            action: "Complete the missing items in the setup checklist".to_string(),
        }
    }

    /// Create a HiveUnreachable reason with default action.
    pub fn hive_unreachable() -> Self {
        Reason::HiveUnreachable {
            action: "The hive may be down or restarting; try Start again shortly".to_string(),
        }
    }

    /// Create a RelayStatusUnreadable reason with default action.
    pub fn relay_status_unreadable() -> Self {
        Reason::RelayStatusUnreadable {
            action: "Check that hivectl and the hive are reachable; the display recovers once the status can be read".to_string(),
        }
    }

    /// Create a RelayStopped reason with default action.
    pub fn relay_stopped() -> Self {
        Reason::RelayStopped {
            action: "Click Start to run it again".to_string(),
        }
    }

    /// Create a RelayStopFailed reason. `button` is what the page of that
    /// relay calls the control that stops it.
    pub fn relay_stop_failed(button: &str) -> Self {
        Reason::RelayStopFailed {
            action: format!("Choose {button} to try again"),
        }
    }

    /// Create a RelaySupervisionCrashed reason with default action.
    pub fn relay_supervision_crashed() -> Self {
        Reason::RelaySupervisionCrashed {
            action: "The display recovers once a check succeeds; restart Forager if it keeps happening".to_string(),
        }
    }

    /// Create a RelayStartFailed reason. The action is the line of `detail`
    /// (what hivectl printed) that names the cause, cut to 200 characters,
    /// or to try again when there is no line at all.
    pub fn relay_start_failed(detail: &str) -> Self {
        let action = match cause_line(detail) {
            Some(line) => line.chars().take(200).collect(),
            None => "Try Start again".to_string(),
        };
        Reason::RelayStartFailed { action }
    }

    /// Create a RoleRefused reason for `role`. The action says in plain
    /// words why the hive refused and what to ask the hive's owner for. In
    /// every case the contributor can also clear the role in Forager and
    /// start again for general work.
    pub fn role_refused(role: &str, why: RoleRefusal) -> Self {
        let action = match why {
            RoleRefusal::NotAllowed => format!(
                "This hive does not let your relay take the role \"{role}\". Ask the hive's owner to allow \"{role}\" for contributors and to grant it to your GitHub login. If they already did, ask them to check your trust level and your limit on relays in this role. Or clear the role to take general work"
            ),
            RoleRefusal::NoGrant => format!(
                "This hive allows the role \"{role}\", but your GitHub login has no grant for it. Ask the hive's owner to grant \"{role}\" to your login, or clear the role to take general work"
            ),
            RoleRefusal::RunnerCap => format!(
                "You already run as many \"{role}\" relays as the hive's owner allows for your login. Stop one of them, or ask the owner to raise the limit (max_runners) on your \"{role}\" grant"
            ),
            RoleRefusal::TrustTooLow => format!(
                "Your trust level on this hive is too low for the role \"{role}\". Ask the hive's owner to raise it, or choose another role"
            ),
            RoleRefusal::UnknownRole => format!(
                "This hive has no role \"{role}\" that a relay can take. Check the spelling, or ask the hive's owner which roles it offers"
            ),
        };
        Reason::RoleRefused {
            role: role.to_string(),
            action,
        }
    }

    /// Create a RoleRefused reason for a role the contributor did not
    /// choose: `asked` is the one chosen in Forager, if any, and `refused`
    /// the one the hive used in its place. An owner's assignment ("Acting
    /// as" on the hive) does that to every relay of the login, so asking
    /// for a grant for the chosen role would not help.
    pub fn assigned_role_refused(refused: &str, asked: Option<&str>) -> Self {
        let chosen = match asked {
            Some(asked) => format!("You chose the role \"{asked}\""),
            None => "You chose no role".to_string(),
        };
        Reason::RoleRefused {
            role: refused.to_string(),
            action: format!(
                "{chosen}, but the hive used \"{refused}\" instead and refused it. The hive's owner has most likely assigned \"{refused}\" to your login. Ask them to set \"Acting as\" for you to \"relay decides\""
            ),
        }
    }

    /// Create a LendingPausedAfterRestart reason with default action.
    pub fn lending_paused_after_restart() -> Self {
        Reason::LendingPausedAfterRestart {
            action: "Choose Start again on the Status page".to_string(),
            several: false,
        }
    }

    /// [`Self::lending_paused_after_restart`] naming the relays that will be
    /// started again.
    pub fn lending_paused_for(relays: &[String]) -> Self {
        let several = relays.len() > 1;
        let relays = match relays {
            [first @ .., last] if !first.is_empty() => format!("{} and {last}", first.join(", ")),
            _ => relays.concat(),
        };
        Reason::LendingPausedAfterRestart {
            action: format!("Start again on the Status page starts {relays}"),
            several,
        }
    }

    /// Create an UpdateAvailable reason with default action.
    pub fn update_available() -> Self {
        Reason::UpdateAvailable {
            action: "Download it from Forager's releases page and install it over this one"
                .to_string(),
        }
    }
}

/// The line of what a failed `hivectl relay start` printed that names the
/// cause. hivectl prints its own error, then the end of the relay's launch
/// log, which ends with what each program that ran another one says about
/// it. So this is the last line that reports an error and names a cause;
/// without one, the last line that is not known to name none; without that
/// either, the last line.
fn cause_line(detail: &str) -> Option<&str> {
    let lines = || {
        detail
            .lines()
            .rev()
            .map(str::trim)
            .filter(|line| !line.is_empty())
    };
    let telling = || lines().filter(|line| !names_no_cause(line));
    telling()
        .find(|line| reports_an_error(line))
        .or_else(|| telling().next())
        .or_else(|| lines().next())
}

/// Whether `line` starts the way an error does: hivectl's and Podman's
/// (`Error: `), hive's launcher's (`ERROR: `, or `✗ ` for its version
/// check), Docker's (`docker: `), and the relay's when its hive refuses it.
fn reports_an_error(line: &str) -> bool {
    let line = line.to_lowercase();
    ["error: ", "docker: ", "✗ ", "authentication with "]
        .iter()
        .any(|start| line.starts_with(start))
}

/// Whether `line` is one that never says why a start failed: the launcher
/// hivectl chose, or that a program run by just, by hivectl's supervisor or
/// by hivectl itself failed. just writes `Recipe` or `recipe`, depending on
/// its version.
fn names_no_cause(line: &str) -> bool {
    let line = line.to_lowercase();
    let says = |start: &str, words: [&str; 2]| {
        line.strip_prefix(start)
            .is_some_and(|rest| words.iter().any(|word| rest.contains(word)))
    };
    line.starts_with("relay launcher: ")
        || says("error: recipe `", ["` failed", "` was terminated"])
        || says("error: relay ", [": exit status ", ": signal: "])
        || says(
            "error: start relay ",
            [": the relay supervisor exited", ": the relay supervisor died"],
        )
}

impl Default for Reason {
    fn default() -> Self {
        Reason::idle()
    }
}

/// Extension: idle with no specific reason (should not normally be used).
impl Reason {
    pub fn idle() -> Self {
        Reason::NoWork {
            action: "Waiting for work".to_string(),
        }
    }
}

/// The stable code a service refusal carries, read back out of the display
/// string `"{text} ({code})"` that the client builds from `Event::Error`.
///
/// The suffix is ` ({code})` at the very end of the string. The code
/// starts with an ASCII letter, followed by zero or more ASCII letters
/// of the same case, digits or underscores. For example, the service emits
/// `START_IN_PROGRESS` and `parse_error`. An ending such as `(os error 2)`
/// gives `None`. The TypeScript parser in `ui/service-error.ts` follows
/// this grammar for errors passed to the page.
pub fn refusal_code(error: &str) -> Option<&str> {
    let inner = error.strip_suffix(')')?;
    let (_, code) = inner.rsplit_once(" (")?;
    let mut chars = code.chars();
    let first = chars.next()?;
    if !first.is_ascii_alphabetic() {
        return None;
    }
    let same_case = |c: char| {
        c == '_'
            || c.is_ascii_digit()
            || if first.is_ascii_uppercase() {
                c.is_ascii_uppercase()
            } else {
                c.is_ascii_lowercase()
            }
    };
    chars.all(same_case).then_some(code)
}

#[cfg(test)]
mod tests {
    use super::refusal_code;

    #[test]
    fn reads_the_codes_matched_by_hand() {
        assert_eq!(
            refusal_code("Forager is still starting up. (START_IN_PROGRESS)"),
            Some("START_IN_PROGRESS")
        );
        assert_eq!(refusal_code("bad command (parse_error)"), Some("parse_error"));
    }

    #[test]
    fn accepts_the_full_code_grammar() {
        // Synthetic codes exercise syntax beyond the codes emitted today.
        assert_eq!(refusal_code("failed (example)"), Some("example"));
        assert_eq!(refusal_code("failed (CODE_2)"), Some("CODE_2"));
        assert_eq!(refusal_code("failed (code_2)"), Some("code_2"));
    }

    #[test]
    fn bracketed_prose_is_not_a_code() {
        assert_eq!(refusal_code("No such file (os error 2)"), None);
        assert_eq!(refusal_code("failed (Os_Error)"), None);
        assert_eq!(refusal_code("failed ()"), None);
        assert_eq!(refusal_code("failed (2code)"), None);
        assert_eq!(refusal_code("failed (_code)"), None);
        assert_eq!(refusal_code("failed (café)"), None);
        assert_eq!(refusal_code("failed (parse_error)\n"), None);
        assert_eq!(refusal_code("(START_IN_PROGRESS)"), None);
        assert_eq!(refusal_code("no brackets"), None);
        assert_eq!(refusal_code("code in the middle (parse_error) more"), None);
    }
}
