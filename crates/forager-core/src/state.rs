//! Shared state snapshot and setup checks.

use crate::hive::openrouter::KeyCredit;
use crate::reason::Reason;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::time::Instant;

/// The single snapshot the service owns and streams to the window.
/// The window renders only this.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ForagerState {
    /// Protocol version for the local channel.
    pub protocol: u32,
    /// Current operational mode.
    pub mode: Mode,
    /// The joined hive, if any.
    pub hive: Option<HiveRef>,
    /// Current relay view, if running.
    pub relay: Option<RelayView>,
    /// Current task view, if any.
    pub task: Option<TaskView>,
    /// Reason for idle or blocked state.
    pub reason: Option<Reason>,
    /// Quota view for the active AI tool.
    pub quota: Option<QuotaView>,
    /// A newer published Forager release, by version, when there is one.
    #[serde(default)]
    pub update_available: Option<String>,
    /// The running Forager version was withdrawn as faulty, with the
    /// version to install instead, when the published known-bad list
    /// names it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub known_bad: Option<KnownBadRelease>,
    /// The agent role the joined hive's relay asks for the next time it
    /// starts, if the contributor set one. A running relay keeps the role
    /// it started with, shown on its [`RelayView`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_role: Option<String>,
    /// The AI tool Forager lends to the joined hive, one of
    /// [`crate::tools::TOOLS`]: the hive's own, or else the default. It cannot
    /// change while a relay runs, so it is also the running relay's.
    #[serde(default = "default_tool")]
    pub tool: String,
    /// The AI tool the joined hive has of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hive_tool: Option<String>,
    /// The AI tool of each hive that has its own, by the hive's hivectl name.
    #[serde(default, skip_serializing_if = "std::collections::HashMap::is_empty")]
    pub hive_tools: std::collections::HashMap<String, String>,
    /// The AI tool of every hive without its own, with what is chosen for it.
    /// Missing only from a service that does not send it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub defaults: Option<Defaults>,
    /// The AI tools an API key is saved for, with the variables the keys are
    /// for. The keys themselves are only in the desktop's password store.
    #[serde(default, skip_serializing_if = "crate::keys::KeyNames::is_empty")]
    pub tool_keys: crate::keys::KeyNames,
    /// The addresses of the contributor's own servers, by AI tool.
    #[serde(default, skip_serializing_if = "crate::keys::Addresses::is_empty")]
    pub tool_addresses: crate::keys::Addresses,
    /// The AI tool each named relay was added with, by the relay's name in
    /// lower case, where hivectl's own record does not say it.
    #[serde(default, skip_serializing_if = "std::collections::HashMap::is_empty")]
    pub relay_tools: std::collections::HashMap<String, String>,
    /// The model and effort the joined hive's relay is given the next time
    /// it starts: its own, or else the defaults. Missing when there is no
    /// model. A running relay keeps what it started with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_model: Option<crate::settings::SavedModel>,
    /// The model and effort, for [`Self::tool`], of every hive without its
    /// own. An empty value is not chosen.
    #[serde(default)]
    pub default_model: crate::settings::SavedModel,
    /// The model and effort the joined hive has of its own. An empty value
    /// follows the default.
    #[serde(default)]
    pub hive_model: crate::settings::SavedModel,
    /// The limits of a relay's container for every hive without its own.
    #[serde(default)]
    pub default_limits: crate::settings::RelayLimits,
    /// The limits the joined hive has of its own. A running relay keeps the
    /// limits it was started with.
    #[serde(default)]
    pub hive_limits: crate::settings::RelayLimits,
    /// When the contributor agreed to the consent statement of this version,
    /// as seconds since the Unix epoch. Missing until then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consent_given_at: Option<u64>,
    /// The share of the AI quota kept for the contributor, in percent, as
    /// it is saved. Here also while no relay runs, so the window can show
    /// it before a start; `quota` has the reserve a running relay is held
    /// at. Missing only from a service that does not send it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quota_reserve_percent: Option<u8>,
    /// The skin chosen for every hive, None for that of the hive Forager works
    /// for (`crate::skin`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skin: Option<String>,
    /// After how many new tasks the next relay ends, 0 for no limit. Only
    /// there for an AI tool whose usage hive cannot read, in place of the
    /// reserve. A running relay has its own, on its [`RelayView`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_limit: Option<u32>,
    /// What OpenRouter last said is left of the limit of the saved key, asked
    /// when the key was saved or a relay started. Missing when it was not asked
    /// or could not be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub openrouter_credit: Option<KeyCredit>,
    /// Whether the last few checks for a newer release all failed, so
    /// nothing is known about newer releases.
    #[serde(default)]
    pub update_check_failing: bool,
    /// When a check for a newer release last got an answer, as seconds
    /// since the Unix epoch, if one ever did. Kept across service
    /// restarts, so the window can say how long the check has had no
    /// answer rather than how long this run has been up. Left out of the
    /// snapshot when no check ever got one, so a window from before the
    /// field existed reads the same state it always did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update_check_last_ok: Option<u64>,
    /// Every relay the service supervises: the joined hive's own relay
    /// (named after its hivectl profile) first, then each named relay
    /// beside it, one row per relay. Windows that read the single `relay`,
    /// `task`, `reason` and `quota` fields keep working: they show the
    /// hive's own relay, whose row this list repeats.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub relays: Vec<RelaySummary>,
    /// The joined hive's address is without encryption and the contributor has
    /// not accepted that: nothing can be started until they do.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub http_unaccepted: bool,
    /// The hives whose unencrypted address was accepted, and that address.
    #[serde(default, skip_serializing_if = "std::collections::HashMap::is_empty")]
    pub http_accepted: std::collections::HashMap<String, String>,
    /// What Forager does by itself once the task it finishes is done, when
    /// the contributor asked for that. Left out of the snapshot otherwise:
    /// "no new tasks" also finishes a task, and keeps the relay afterwards.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_task: Option<AfterTask>,
    /// The relay start that is under way, from the moment it was asked for:
    /// while it takes longer than usual, also whether its container image is
    /// being downloaded. A `Quit` or an `Exit` cancels it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub starting: Option<StartingRelay>,
    /// The agent role saved for each relay, by relay name: what a relay
    /// asks its hive for the next time it starts. Unlike `relays`, it also
    /// covers named relays that are not running. A relay without a role has
    /// no entry.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub relay_roles: HashMap<String, String>,
    /// The named relays that ended without being asked to, each with the reason,
    /// until it is started or removed, or the contributor dismisses it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ended: Vec<RelaySummary>,
    /// The limits each named relay has of its own, by relay name in lower
    /// case. What is not here comes from its hive.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub relay_limits: HashMap<String, crate::settings::RelayLimits>,
    /// The limits this service last started each relay with, by relay name in
    /// lower case. A relay it found running has none here.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub started_limits: HashMap<String, crate::settings::RelayLimits>,
    /// How many copies of a relay run at once, by relay name in lower case. A
    /// relay without an entry runs once.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub relay_copies: HashMap<String, u32>,
    /// Why fewer copies run than were asked for, by relay name in lower case.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub copies_short: HashMap<String, String>,
    /// The relays that ran until a restart and have not started again, with their
    /// copies, for the card of the Status page. Empty while nothing runs and
    /// `reason` says it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_started_again: Vec<String>,
    /// Deadline for handing back a paused task.
    #[serde(skip)]
    pub hold_deadline: Option<Instant>,
    /// First-run setup checklist results.
    pub setup: SetupChecks,
    /// Capabilities of hivectl and the joined hive.
    pub capabilities: Capabilities,
}

/// The AI tool of every hive without its own, and what is chosen for it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Defaults {
    pub tool: String,
    /// Its model and effort for a hive without its own. An empty value is not
    /// chosen.
    pub model: crate::settings::SavedModel,
    /// After how many new tasks its relay ends, 0 for no limit, for a tool whose
    /// usage hive cannot read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_limit: Option<u32>,
}

/// The tool of a service from before there was a choice.
fn default_tool() -> String {
    crate::join::DEFAULT_TOOL.to_string()
}

// Manual Eq implementation skipping hold_deadline (Instant doesn't implement Eq)
impl Eq for ForagerState {}

/// A relay start that is under way. A `Quit` or an `Exit` cancels it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StartingRelay {
    /// The relay's name; the hive's name for the hive's own relay.
    pub relay: String,
    /// Whether the relay's container image is being downloaded.
    pub downloading: bool,
    /// When the start began, in seconds since the Unix epoch.
    pub since: u64,
    /// How much of that image is downloaded, when hivectl says so.
    #[serde(default)]
    pub pull: Option<ImagePull>,
}

/// How much of a container image is downloaded, in bytes. What the computer
/// already had counts as downloaded.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct ImagePull {
    pub done: u64,
    pub total: u64,
}

/// What Forager does once the task it finishes is done.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "PascalCase")]
pub enum AfterTask {
    /// Stop every relay and take no more tasks.
    Stop,
    /// Stop every relay, then end Forager itself.
    Quit,
}

/// Operational mode of the service.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "PascalCase")]
pub enum Mode {
    /// Actively working on a task.
    Working,
    /// Paused by user request.
    Paused,
    /// Draining: finishing current task, taking no new work.
    Draining,
    /// Idle with no work available.
    Idle,
    /// Needs user attention (login, consent, etc.).
    NeedsAttention,
}

/// Reference to a joined hive.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HiveRef {
    pub hub_url: String,
    pub hive_name: String,
    pub description: Option<String>,
    pub open_work_count: u32,
}

/// View of the relay status.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RelayView {
    pub hive_name: String,
    pub status: RelayStatus,
    pub isolation: String,
    pub version: String,
    /// The agent role this relay asked its hive for when it started, if
    /// any. The hive's owner can still assign the login another role.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    /// The model and effort Forager started this relay with, if it gave it
    /// any. Unlike [`ForagerState::relay_model`], the choice for the next
    /// start, it stays the same for as long as the relay runs. An adopted
    /// relay has none: hivectl does not say what it was started with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<crate::settings::SavedModel>,
    /// How many new tasks it has taken, when it was started with a limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tasks: Option<crate::hive::TaskCount>,
    /// What it does without its hive's task, or beside it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub beside: Vec<BesideView>,
}

impl RelayView {
    /// Have it say that the relay has stopped, which ends all it did.
    pub fn stop(&mut self) {
        self.status = RelayStatus::Stopped;
        self.beside.clear();
    }
}

/// Something a relay does by itself for the contributor's own pull requests.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BesideView {
    pub kind: BesideKind,
    /// Both are empty for a review.
    pub repository: String,
    pub issue_or_pr: String,
    pub elapsed_seconds: u64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum BesideKind {
    /// It repairs one pull request.
    Repair,
    /// It looks at all the open ones for comments.
    Review,
}

/// Relay status from hivectl.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum RelayStatus {
    Starting,
    Ready,
    Working,
    Paused,
    Draining,
    Stopped,
    Error(String),
}

/// One relay's row in the state's list of relays: what that relay is
/// doing, on its own, whether it is the joined hive's own relay or a named
/// relay beside it. The window renders one row per relay from these.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RelaySummary {
    /// The relay's hivectl name: the hive's profile for the hive's own
    /// relay, the name it was saved under for a named relay.
    pub name: String,
    /// What this relay is doing.
    pub mode: Mode,
    pub relay: Option<RelayView>,
    pub task: Option<TaskView>,
    pub reason: Option<Reason>,
    pub quota: Option<QuotaView>,
    /// The agent role this relay asked its hive for when it started, if
    /// any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    /// What Forager does once this relay's task is done, as
    /// [`ForagerState::after_task`]. Missing for a relay that goes on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_task: Option<AfterTask>,
}

/// View of the current task.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TaskView {
    pub repository: String,
    pub issue_or_pr: String,
    pub elapsed_seconds: u64,
    pub progress: Option<String>,
}

/// Quota view for the active AI tool.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct QuotaView {
    pub tool: String,
    pub percent_remaining: u8,
    pub reserve_percent: u8,
    pub window_reset_seconds: Option<u64>,
}

/// A published Forager release that was withdrawn because of a fault: the
/// faulty `version` and the good [`KnownBadRelease::install`] version to
/// install instead.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct KnownBadRelease {
    /// The withdrawn version.
    pub version: String,
    /// The version to install instead.
    pub install: String,
}

/// First-run setup checklist: each item is Ok or Missing with a fix hint.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SetupChecks {
    #[serde(flatten)]
    pub prerequisites: SetupPrerequisites,
    pub consent: CheckResult,
}

/// Whether a relay does anything: its hive's task, or something beside it.
fn works(task: &Option<TaskView>, relay: &Option<RelayView>) -> bool {
    task.is_some() || relay.as_ref().is_some_and(|relay| !relay.beside.is_empty())
}

impl RelaySummary {
    pub fn works(&self) -> bool {
        works(&self.task, &self.relay)
    }
}

impl ForagerState {
    /// Whether the hive's own relay does anything.
    pub fn works(&self) -> bool {
        works(&self.task, &self.relay)
    }
}

/// Host and sign-in checks reported by the window.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SetupPrerequisites {
    pub container_runtime: CheckResult,
    pub hivectl: CheckResult,
    pub github_signin: CheckResult,
    pub claude_signin: CheckResult,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "PascalCase")]
pub enum CheckResult {
    Ok,
    Missing { fix: String },
}

/// Capabilities of hivectl and the joined hive.
/// Drives feature fallbacks.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct Capabilities {
    /// hivectl supports relay control verbs (start, stop, pause, resume, drain, hand-back, status) with JSON output.
    pub hivectl_relay_control: bool,
    /// hivectl can pause a running relay's agent and resume it (`relay.pause`).
    pub hivectl_relay_pause: bool,
    /// hivectl can run copies of a relay and stop one of them alone
    /// (`relay.copies`).
    #[serde(default)]
    pub hivectl_relay_copies: bool,
    /// hivectl can change or clear a hive profile’s own AI tool.
    #[serde(default)]
    pub hivectl_set_ai_tool: bool,
    /// hivectl can have a relay take no work at all, repairs of its own pull
    /// requests included (`relay.intake`).
    #[serde(default)]
    pub hivectl_relay_intake: bool,
    /// hivectl supports machine-readable output for mutating commands.
    pub hivectl_json_output: bool,
    /// hivectl includes relays in its listings.
    pub hivectl_relays_in_list: bool,
    /// hivectl has version and capabilities command.
    pub hivectl_version_caps: bool,
    /// Hive supports paused task state with max hold.
    pub hive_paused_state: bool,
    /// Maximum hold time for paused tasks in minutes (if hive_paused_state).
    pub hive_max_hold_minutes: Option<u32>,
    /// Hive supports explicit hand-back message.
    pub hive_hand_back: bool,
    /// Hive reports expired login to the hive.
    pub hive_login_hold: bool,
    /// Hive holds work by default when quota is unreadable.
    pub hive_quota_hold: bool,
    /// hivectl accepts GitHub sign-in via stdin.
    pub hivectl_github_signin: bool,
    /// Profiles schema policy prevents older tools from dropping newer fields.
    pub profiles_schema_policy: bool,
    /// Hub listing includes description and open work count.
    pub hub_descriptions: bool,
    /// Hive records registering client.
    pub registering_client: bool,
    /// Hive fake hub and fake AI tool available as test fixture.
    pub fake_hub_fixture: bool,
    /// AI tool sign-in from inside container with browser link.
    pub claude_signin_in_container: bool,
}

impl Capabilities {
    /// Minimum required capabilities for Forager to work.
    pub fn meets_minimum(&self) -> bool {
        self.hivectl_relay_control
            && self.hivectl_json_output
            && self.hivectl_version_caps
            && self.hivectl_github_signin
            && self.profiles_schema_policy
    }

    /// Check if a specific capability is present, with fallback description.
    pub fn check(&self, cap: Capability) -> CapabilityCheck {
        let (present, fallback) = match cap {
            Capability::RelayControl => (self.hivectl_relay_control, "relay control via signals only"),
            Capability::RelayPause => (self.hivectl_relay_pause, "stop or drain instead"),
            Capability::PausedState => (self.hive_paused_state, "hand-back at ~25 minutes"),
            Capability::HandBack => (self.hive_hand_back, "hand-back at lease expiry"),
            Capability::LoginHold => (self.hive_login_hold, "no login expiry notification"),
            Capability::QuotaHold => (self.hive_quota_hold, "admits unmeasurable tools with warning"),
            Capability::HubDescriptions => (self.hub_descriptions, "hive list without descriptions"),
        };
        CapabilityCheck { present, fallback }
    }
}

/// Capability names for checking.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Capability {
    RelayControl,
    RelayPause,
    PausedState,
    HandBack,
    LoginHold,
    QuotaHold,
    HubDescriptions,
}

/// Result of a capability check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapabilityCheck {
    pub present: bool,
    pub fallback: &'static str,
}
