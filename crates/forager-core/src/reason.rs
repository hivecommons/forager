//! Stable reason codes with plain-language text and optional actions.

use serde::{Deserialize, Serialize};

/// A stable code plus plain-language text and an optional action.
/// Every idle cause in the spec has exactly one reason code.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "PascalCase")]
pub enum Reason {
    /// User explicitly paused.
    Paused { action: String },
    /// An acknowledged release after the pause timer elapsed.
    PauseHandedBack { action: String },
    /// The user chose to stop taking work.
    NoNewTasks { action: String },
    /// Finishing the current task before shutting down.
    FinishingBeforeQuit { action: String },
    /// The service verified that its relay stopped without a held task.
    QuitComplete { action: String },
    /// Hive has not confirmed a requested release or stop.
    StopUnconfirmed { action: String },
    /// No work available from the hive.
    NoWork { action: String },
    /// Quota reserve reached; waiting for reset.
    QuotaReserveReached { action: String },
    /// Quota cannot be measured; not starting work.
    QuotaUnmeasurable { action: String },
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
    /// Consent not yet given for this hive/tool.
    ConsentNeeded { action: String },
    /// Setup incomplete (hivectl, sign-in, etc.).
    SetupIncomplete { action: String },
    /// Newer Forager version available.
    UpdateAvailable { action: String },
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
            Reason::PauseHandedBack { .. } => "PAUSE_HANDED_BACK",
            Reason::NoNewTasks { .. } => "NO_NEW_TASKS",
            Reason::FinishingBeforeQuit { .. } => "FINISHING_BEFORE_QUIT",
            Reason::QuitComplete { .. } => "QUIT_COMPLETE",
            Reason::StopUnconfirmed { .. } => "STOP_UNCONFIRMED",
            Reason::NoWork { .. } => "NO_WORK",
            Reason::QuotaReserveReached { .. } => "QUOTA_RESERVE_REACHED",
            Reason::QuotaUnmeasurable { .. } => "QUOTA_UNMEASURABLE",
            Reason::LoginExpired { .. } => "LOGIN_EXPIRED",
            Reason::ModelNotAccepted { .. } => "MODEL_NOT_ACCEPTED",
            Reason::HiveTooOld { .. } => "HIVE_TOO_OLD",
            Reason::FeatureMissing { .. } => "FEATURE_MISSING",
            Reason::RuntimeMissing { .. } => "RUNTIME_MISSING",
            Reason::ConsentNeeded { .. } => "CONSENT_NEEDED",
            Reason::SetupIncomplete { .. } => "SETUP_INCOMPLETE",
            Reason::UpdateAvailable { .. } => "UPDATE_AVAILABLE",
        }
    }

    /// Get the plain-language text for display and screen readers.
    pub fn text(&self) -> &'static str {
        match self {
            Reason::Paused { .. } => "Paused by you",
            Reason::PauseHandedBack { .. } => "Your paused task was handed back to the hive",
            Reason::NoNewTasks { .. } => "Taking no new tasks",
            Reason::FinishingBeforeQuit { .. } => "Finishing the current task before quitting",
            Reason::QuitComplete { .. } => "Relay stopped; no task held",
            Reason::StopUnconfirmed { .. } => "Hive has not confirmed that the task was released or the relay stopped",
            Reason::NoWork { .. } => "No work available from the hive",
            Reason::QuotaReserveReached { .. } => "Quota reserve reached; waiting for reset",
            Reason::QuotaUnmeasurable { .. } => "Cannot measure quota; not starting work",
            Reason::LoginExpired { which, .. } => match which {
                LoginType::Github => "GitHub login expired",
                LoginType::Claude => "Claude Code login expired",
            },
            Reason::ModelNotAccepted { .. } => "Chosen model not accepted by this hive",
            Reason::HiveTooOld { .. } => "Hive version too old for Forager",
            Reason::FeatureMissing { what, .. } => match what.as_str() {
                "relay_control" => "This hivectl cannot start or control relays yet",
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
            Reason::UpdateAvailable { .. } => "A newer Forager version is available",
        }
    }

    /// Get the suggested action for the user, if any.
    pub fn action(&self) -> Option<&str> {
        match self {
            Reason::Paused { action }
            | Reason::PauseHandedBack { action }
            | Reason::NoNewTasks { action }
            | Reason::FinishingBeforeQuit { action }
            | Reason::QuitComplete { action }
            | Reason::StopUnconfirmed { action } => Some(action),
            Reason::NoWork { action } => Some(action),
            Reason::QuotaReserveReached { action } => Some(action),
            Reason::QuotaUnmeasurable { action } => Some(action),
            Reason::LoginExpired { action, .. } => Some(action),
            Reason::ModelNotAccepted { action } => Some(action),
            Reason::HiveTooOld { action } => Some(action),
            Reason::FeatureMissing { action, .. } => Some(action),
            Reason::RuntimeMissing { action } => Some(action),
            Reason::ConsentNeeded { action } => Some(action),
            Reason::SetupIncomplete { action } => Some(action),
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

    /// Create a QuotaReserveReached reason with default action.
    pub fn quota_reserve_reached() -> Self {
        Reason::QuotaReserveReached {
            action: "Work will resume after your quota resets".to_string(),
        }
    }

    /// Create a QuotaUnmeasurable reason with default action.
    pub fn quota_unmeasurable() -> Self {
        Reason::QuotaUnmeasurable {
            action: "Use an AI tool with measurable quota, or check your subscription".to_string(),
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

    /// Create an UpdateAvailable reason with default action.
    pub fn update_available() -> Self {
        Reason::UpdateAvailable {
            action: "Update Forager from your package source".to_string(),
        }
    }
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
