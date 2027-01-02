//! Hive client interface — the single boundary to hive.

pub mod activity;
pub mod address;
pub mod descriptions;
#[cfg(any(test, feature = "test-support"))]
pub mod fake;
pub mod hivectl;
pub mod http;
pub mod openrouter;

use crate::state::{BesideKind, Capabilities, HiveRef, ImagePull};
use crate::reason::Reason;
use std::collections::HashMap;
use std::sync::Arc;

/// Hive listing from hub API.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct HiveListing {
    /// The hivectl profile name the hive is joined under.
    pub name: String,
    /// The hub's own id for the hive, when the listing gives one.
    #[serde(default)]
    pub id: Option<String>,
    pub description: Option<String>,
    /// Open contributor work, when the hub reports it. `None` is unknown,
    /// not zero.
    #[serde(default)]
    pub open_work: Option<u32>,
    /// The hive's own contributor hub, which joining registers with, when
    /// the listing gives one.
    #[serde(default)]
    pub hub_url: Option<String>,
    /// The organisation the hive works for, when the listing gives one.
    #[serde(default)]
    pub org: Option<String>,
    /// The project's display name, when the listing gives one.
    #[serde(default)]
    pub title: Option<String>,
    /// The primary repository, `owner/name`, when the listing gives one.
    #[serde(default)]
    pub repository: Option<String>,
    /// Whether the hive is online. `None` is unknown; only `Some(false)`
    /// means it cannot be joined now.
    #[serde(default)]
    pub online: Option<bool>,
    /// The hive asks contributors to request access on the hub's hive list
    /// page before they join (hosted hives on the public registry).
    #[serde(default)]
    pub needs_access: bool,
}

/// A hive hivectl has a profile for: one the contributor has joined.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct JoinedHive {
    pub name: String,
    #[serde(default)]
    pub hub: String,
    /// The hive the relay asks for work first.
    #[serde(default)]
    pub active: bool,
    /// Kept, but taking no new work.
    #[serde(default)]
    pub disabled: bool,
    /// The AI tools the hive's own relay can run, by Forager's names, when
    /// hivectl has one saved for the hive: several when they share a name in
    /// hivectl. hivectl's name for one Forager cannot lend. Empty when none is
    /// saved, and then the relay runs the one Forager gives.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub own_tools: Vec<String>,
    /// The named relays saved beside the hive's own (a hivectl `hives add
    /// <hive> --relay <name>` for each), when hivectl's `hives list`
    /// reports them. Empty with an older hivectl.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub relays: Vec<String>,
    /// The AI tool hivectl has saved for each of `relays`, by relay name:
    /// Forager's name for it, or hivectl's for one Forager cannot lend.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub relay_tools: HashMap<String, String>,
    /// The model and effort hivectl has saved for each of `relays`, by relay
    /// name. An older hivectl does not report them.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub relay_models: HashMap<String, crate::settings::SavedModel>,
}

impl JoinedHive {
    /// The AI tool of the named relay `name`, when hivectl has it saved.
    pub fn relay_tool(&self, name: &str) -> Option<&str> {
        self.relay_tools
            .iter()
            .find(|(relay, _)| relay.eq_ignore_ascii_case(name))
            .map(|(_, tool)| tool.as_str())
    }
}

/// Model admission check result.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct Admission {
    pub allowed: bool,
    pub reason: Option<String>,
    pub accepted_models: Vec<String>,
    /// `accepted_models` are glob patterns, not exact model names.
    #[serde(default)]
    pub accepted_models_are_patterns: bool,
    pub min_effort: Option<String>,
    /// Advice the hive sends with an answer that allows. It sends one when
    /// its model list is in force and the check named no model.
    #[serde(default)]
    pub note: Option<String>,
}

/// Relay status from hivectl.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct RelayStatus {
    pub hive: String,
    pub status: String,
    pub readiness: HashMap<String, String>,
    pub idle_reason: Option<String>,
    /// The sign-in a `login_expired` hold is for: `github` or `ai_tool`.
    #[serde(default)]
    pub login: Option<String>,
    pub current_task: Option<RelayTask>,
    pub isolation: Option<String>,
    pub version: Option<String>,
    /// The relay's quota reading, when it reports one.
    #[serde(default)]
    pub quota: Option<RelayQuota>,
    /// How many new tasks the relay has taken, when it was started with a
    /// limit.
    #[serde(default)]
    pub tasks: Option<TaskCount>,
    /// What the relay does without the current task, or beside it. An older
    /// hivectl does not say.
    #[serde(default)]
    pub beside: Vec<(BesideKind, RelayTask)>,
    /// The relay takes no work at all, repairs of its own pull requests
    /// included.
    #[serde(default)]
    pub intake_stopped: bool,
}

/// The [`RelayStatus::idle_reason`] of a relay that is `stopped` and that
/// hivectl still starts, such as while its container image is downloaded.
pub const STILL_STARTING: &str = "still_starting";

/// The new tasks of a relay that was started with a limit. Work on its own
/// pull requests does not count.
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct TaskCount {
    /// May be without the task that is running: hive counts that one late.
    pub taken: u32,
    pub limit: u32,
    /// The relay takes no more. It still works on its own pull requests until
    /// none of them waits for it, and then ends by itself.
    pub done: bool,
}

/// A percentage hivectl may print with a fraction (`42.5`, from a quota
/// reading file), as a whole percent from 0 to 100, rounded down: Forager
/// never counts more quota left than the reading says.
fn percent_rounded_down<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<u8>, D::Error> {
    let value = <Option<f64> as serde::Deserialize>::deserialize(d)?;
    Ok(value.map(|v| v.clamp(0.0, 100.0).floor() as u8))
}

/// Like [`percent_rounded_down`], rounded up: Forager never holds back less
/// than the reserve says.
fn percent_rounded_up<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<u8>, D::Error> {
    let value = <Option<f64> as serde::Deserialize>::deserialize(d)?;
    Ok(value.map(|v| v.clamp(0.0, 100.0).ceil() as u8))
}

/// The quota reading a relay reports in its status.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct RelayQuota {
    /// Where the reading comes from: `automatic`, `file`, or `unprovisioned`
    /// when the relay has no route to a reading at all.
    #[serde(default)]
    pub source: String,
    /// The reading's own state when it is not usable, such as `unknown` or
    /// `stale`.
    #[serde(default)]
    pub state: Option<String>,
    /// Why there is no `left_percent`, in hive's word for it. None from a
    /// hivectl before 6.434.0.
    #[serde(default)]
    pub cause: Option<String>,
    /// Quota left in the tightest window, in percent.
    #[serde(default, deserialize_with = "percent_rounded_down")]
    pub left_percent: Option<u8>,
    /// The reserve the relay holds back, in percent.
    #[serde(default, deserialize_with = "percent_rounded_up")]
    pub reserve_percent: Option<u8>,
    /// Seconds until the window that is below the reserve resets.
    #[serde(default)]
    pub reset_seconds: Option<u64>,
    /// The AI tool the reading is for.
    #[serde(default)]
    pub tool: Option<String>,
}

/// Current task in relay status.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct RelayTask {
    pub repository: String,
    pub issue_or_pr: String,
    pub started_at: String,
    /// When the hive takes a paused task back, when the relay reports one.
    #[serde(default)]
    pub hold_deadline: Option<String>,
}

/// Capabilities of hivectl and the hive.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct HiveCapabilities {
    pub hivectl_version: String,
    pub hivectl_capabilities: Vec<String>,
    pub hive_version: Option<String>,
    pub hive_capabilities: Vec<String>,
}

/// Minimum required hivectl version.
pub const MIN_HIVECTL_VERSION: &str = "0.1.0";

/// Minimum required hive API version.
pub const MIN_HIVE_API_VERSION: &str = "1.0";

/// The model and reasoning effort one relay start asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RelayModel<'a> {
    /// The model's name, as the AI tool takes it.
    pub model: &'a str,
    /// The reasoning effort, such as `high`.
    pub effort: &'a str,
}

/// What makes a call to hivectl once or several times, and says how it ended.
pub type Repeat<'a> = &'a mut dyn FnMut(&dyn Fn() -> Result<(), HiveError>) -> Result<(), HiveError>;

/// The single boundary to hive. All hivectl invocations and HTTP calls go through this.
pub trait Hive: Send + Sync {
    /// Get combined capabilities of hivectl and the joined hive.
    fn capabilities(&self) -> Result<Capabilities, HiveError>;

    /// List hives on a hub with descriptions and open work counts, from the
    /// hub's public `GET /api/registry`, or `GET /api/hives` on a hub that
    /// does not serve the registry.
    fn hubs_hives(&self, hub: &str) -> Result<Vec<HiveListing>, HiveError>;

    /// Check if a model and effort are accepted by a joined hive, through
    /// the hive's `GET /api/contribute/check`.
    fn check_model(
        &self,
        hive: &str,
        tool: &str,
        model: &str,
        effort: &str,
    ) -> Result<Admission, HiveError>;

    /// Whether a joined hive accepts each of `models` at `effort`, in the
    /// order of `models`. `None` stands for a model the hive gave no usable
    /// answer about. This asks one after the other; a client that can ask
    /// together does.
    fn check_models(
        &self,
        hive: &str,
        tool: &str,
        models: &[&str],
        effort: &str,
    ) -> Result<Vec<Option<bool>>, HiveError> {
        let accepts = |model: &&str| self.check_model(hive, tool, model, effort).ok().map(|a| a.allowed);
        Ok(models.iter().map(accepts).collect())
    }

    /// Join a hive on a hub, adding it to hivectl's profiles.
    fn join(&self, hub: &str, hive: &str) -> Result<HiveRef, HiveError>;

    /// The hives joined so far, read from hivectl's profiles each time, so a
    /// change made with hivectl shows here.
    fn joined_hives(&self) -> Result<Vec<JoinedHive>, HiveError>;

    /// The version a joined hive reports, or `None` when it reports none.
    fn hive_version(&self, hive: &str) -> Result<Option<String>, HiveError>;

    /// Start the relay saved as `profile` (a hivectl profile or named
    /// relay) with a quota reserve. With a `role`, the relay asks the hive
    /// for that agent role (hive's `HIVE_AGENT_ROLE`); without one it takes
    /// general work. With a `model`, the relay is given that model and
    /// effort; a model or effort the profile saves in hivectl wins over the
    /// one given here. Without one it runs what the profile saves, or the
    /// AI tool's defaults.
    fn relay_start(
        &self,
        profile: &str,
        reserve_percent: u8,
        role: Option<&str>,
        model: Option<RelayModel<'_>>,
    ) -> Result<(), HiveError>;

    /// This client, starting relays with `limits`. `None` from a client that
    /// has no use for them.
    fn with_limits(&self, _limits: crate::settings::RelayLimits) -> Option<Arc<dyn Hive>> {
        None
    }

    /// The API keys saved for AI tools, when this client gives them to the
    /// relays it starts.
    fn tool_keys(&self) -> Option<std::sync::Arc<crate::keys::ToolKeys>> {
        None
    }

    /// What OpenRouter says is left of the limit of the key saved for the AI
    /// tool `tool`. `None` for any other tool, and when that cannot be read.
    fn key_credit(&self, _tool: &str) -> Option<openrouter::KeyCredit> {
        None
    }

    /// [`Hive::relay_start`] for the AI tool `tool`, one of
    /// [`crate::tools::TOOLS`]. A tool whose usage hive cannot read runs
    /// without hive's check of that usage, and ends after `max_new_tasks` new
    /// tasks; `None` is no limit. For any other tool it has no meaning. The
    /// default can start only Claude Code.
    #[allow(clippy::too_many_arguments)]
    fn relay_start_with_tool(
        &self,
        profile: &str,
        reserve_percent: u8,
        role: Option<&str>,
        tool: &str,
        model: Option<RelayModel<'_>>,
        max_new_tasks: Option<u32>,
    ) -> Result<(), HiveError> {
        let _ = max_new_tasks;
        if tool == crate::join::DEFAULT_TOOL {
            return self.relay_start(profile, reserve_percent, role, model);
        }
        Err(HiveError::CapabilityMissing {
            capability: "relay_tool".to_string(),
            fallback: "choose Claude Code as the AI tool".to_string(),
        })
    }

    /// [`Hive::relay_start_with_tool`] for a start somebody can watch and
    /// cancel: it answers after a short wait, with an error that says the
    /// relay is still being started. Asked again, it goes on waiting for that
    /// relay.
    #[allow(clippy::too_many_arguments)]
    fn relay_start_step(
        &self,
        profile: &str,
        reserve_percent: u8,
        role: Option<&str>,
        tool: &str,
        model: Option<RelayModel<'_>>,
        max_new_tasks: Option<u32>,
    ) -> Result<(), HiveError> {
        self.relay_start_with_tool(profile, reserve_percent, role, tool, model, max_new_tasks)
    }

    /// Start a relay with `repeat`, which makes the call it is given, a
    /// [`Hive::relay_start_step`], as often as it needs. What the start hands
    /// on, such as a key from the password store, is read before the first.
    #[allow(clippy::too_many_arguments)]
    fn relay_start_steps(
        &self,
        profile: &str,
        reserve_percent: u8,
        role: Option<&str>,
        tool: &str,
        model: Option<RelayModel<'_>>,
        max_new_tasks: Option<u32>,
        repeat: Repeat<'_>,
    ) -> Result<(), HiveError> {
        repeat(&|| self.relay_start_step(profile, reserve_percent, role, tool, model, max_new_tasks))
    }

    /// Get the status of the relay saved as `name` (the profile it runs
    /// for, or a named relay).
    fn relay_status(&self, name: &str) -> Result<RelayStatus, HiveError>;

    /// How much of the container image of the relay saved as `name` is
    /// downloaded, while its start downloads it. `None` when hivectl does not
    /// say: an older one never does.
    fn image_pull(&self, _name: &str) -> Option<ImagePull> {
        None
    }

    /// Pause the relay saved as `name`: the current task's agent stops (no
    /// new tool calls or output) and the relay takes no new work. The call
    /// answers once the agent has stopped, within the ten seconds
    /// docs/hive-changes/hivectl-relay-control.md allows, so a pause never
    /// fakes an agent it could not stop.
    fn relay_pause(&self, name: &str) -> Result<(), HiveError>;

    /// Resume the relay saved as `name`: the paused task continues, or a
    /// drain is undone and the relay takes work again.
    fn relay_resume(&self, name: &str) -> Result<(), HiveError>;

    /// Drain the relay saved as `name` (finish current task, take no new
    /// work).
    fn relay_drain(&self, name: &str) -> Result<(), HiveError>;

    /// Have the relay saved as `name` take no work at all, or lift that. A drain
    /// alone leaves it the repairs of its own pull requests. hivectl answers
    /// once the relay does it.
    fn relay_intake(&self, _name: &str, _stop: bool) -> Result<(), HiveError> {
        Err(HiveError::CapabilityMissing {
            capability: "relay.intake".to_string(),
            fallback: "update hivectl".to_string(),
        })
    }

    /// Hand back the current task immediately on the relay saved as `name`.
    fn relay_hand_back(&self, name: &str) -> Result<(), HiveError>;

    /// Stop the relay saved as `name`.
    fn relay_stop(&self, name: &str) -> Result<(), HiveError>;

    /// Save a second, named relay for `hive`, which is already joined
    /// (hivectl `hives add <hive> --relay <name>`). The named relay gets
    /// its own instance directory, PID record, supervisor lock, launch log
    /// and container, and uses its name as its session on the hive, so it
    /// does not collide with the hive's own relay. hivectl requires a model
    /// and saves the AI tool `tool` and `model` with the relay, which runs
    /// them at every start.
    ///
    /// The default refuses: an older hivectl without `hives add --relay`
    /// cannot save one, and the contributor runs the second relay with
    /// hivectl in a shell instead.
    fn hive_add_relay(
        &self,
        _hive: &str,
        _name: &str,
        _tool: &str,
        _model: RelayModel<'_>,
    ) -> Result<(), HiveError> {
        Err(HiveError::CapabilityMissing {
            capability: "hives.add.relay".to_string(),
            fallback: "run the second relay with hivectl in a shell".to_string(),
        })
    }

    /// Change or clear the AI tool saved on the hive's own profile.
    fn hive_set_ai_tool(&self, _name: &str, _tool: Option<&str>) -> Result<(), HiveError> {
        Err(HiveError::CapabilityMissing {
            capability: "hives.set_ai_tool".to_string(),
            fallback: "choose the saved tool or add a relay for another tool".to_string(),
        })
    }

    /// Change the model and effort saved for the named relay `name`, which runs
    /// `tool`. A relay that runs keeps its own until its next start.
    fn hive_edit_relay(&self, name: &str, tool: &str, model: RelayModel<'_>) -> Result<(), HiveError> {
        let _ = (name, tool, model);
        Err(HiveError::CapabilityMissing {
            capability: "hives.relay_edit".to_string(),
            fallback: "remove the relay and add it again".to_string(),
        })
    }

    /// The memory programs can still get on this computer, in GB, when that
    /// can be read.
    fn free_memory_gb(&self) -> Option<u64> {
        crate::computer::read().free_memory_gb
    }

    /// Remove the relay saved as `name` (hivectl `hives remove`), taking its
    /// instance directory and records with it. A relay that is running must
    /// be stopped first; hivectl refuses otherwise.
    fn hive_remove_relay(&self, _name: &str) -> Result<(), HiveError> {
        Err(HiveError::CapabilityMissing {
            capability: "hives.remove.relay".to_string(),
            fallback: "remove the relay with hivectl in a shell".to_string(),
        })
    }

    /// Provide GitHub sign-in token via stdin.
    fn github_sign_in(&self, token: &str) -> Result<(), HiveError>;

    /// Let `how_long` pass before asking the relay again. Blocks the calling
    /// thread. Here so that a test's fake can count the time instead of
    /// spending it.
    fn wait(&self, how_long: std::time::Duration) {
        std::thread::sleep(how_long);
    }

    /// The time that [`Hive::wait`] passes. Here for the same reason.
    fn now(&self) -> std::time::Instant {
        std::time::Instant::now()
    }
}

/// Errors from hive operations.
#[derive(Debug, Clone, thiserror::Error)]
pub enum HiveError {
    #[error("hivectl not found: {0}")]
    HivectlNotFound(String),

    #[error("hivectl version too old: {found}, minimum: {minimum}")]
    HivectlTooOld { found: String, minimum: String },

    #[error("hive version too old: {found}, minimum: {minimum}")]
    HiveTooOld { found: String, minimum: String },

    #[error("capability missing: {capability}, fallback: {fallback}")]
    CapabilityMissing { capability: String, fallback: String },

    #[error("hivectl command failed: {command}, exit code: {code}, stderr: {stderr}")]
    HivectlFailed {
        command: String,
        code: i32,
        stderr: String,
    },

    #[error("{0}")]
    HttpFailed(String),

    #[error("HTTP redirect refused: {from} -> {to}")]
    RedirectRefused { from: String, to: String },

    #[error("JSON parse failed: {0}")]
    JsonParseFailed(String),

    #[error("token leaked in command line or output")]
    TokenLeaked,

    #[error("waiting for {hive} to approve your request to contribute")]
    AccessPending { hive: String },

    #[error("consent required")]
    ConsentRequired,

    #[error("quota unmeasurable for tool {tool}")]
    QuotaUnmeasurable { tool: String },

    #[error("login expired: {which}")]
    LoginExpired { which: String },

    #[error("model not accepted: {model}")]
    ModelNotAccepted { model: String },

    /// What is missing on this computer, in a sentence to show.
    #[error("{0}")]
    SetupIncomplete(String),

    #[error("IO error: {0}")]
    Io(String),

    /// An address that cannot be used, or that no hive answers at, in a
    /// sentence to show.
    #[error("{0}")]
    Address(String),

    /// Any other failure, in words to show.
    #[error("{0}")]
    Other(String),
}

impl HiveError {
    /// Whether this error's text carries something that looks like a GitHub
    /// token, so it can be neither shown nor logged. hivectl reports hive's
    /// and the relay's output verbatim in its failures, so the question is
    /// answered here, behind the [`Hive`] interface, rather than of the
    /// error's words wherever it lands.
    pub fn carries_token(&self) -> bool {
        crate::hive::hivectl::contains_token(&self.to_string())
    }

    /// The service's stable code when a join fails with this error: a hive
    /// that has not approved the request yet is waiting, not failing, so it
    /// has a code of its own for the window to tell it from a refusal. The
    /// words of the error are presentation and may change in any release;
    /// this code is the part the window may match on.
    pub fn join_refusal_code(&self) -> &'static str {
        match self {
            HiveError::AccessPending { .. } => "ACCESS_PENDING",
            _ => "JOIN_FAILED",
        }
    }

    /// Convert to a user-facing Reason.
    pub fn to_reason(&self) -> Reason {
        match self {
            HiveError::HivectlTooOld { .. } | HiveError::HiveTooOld { .. } => {
                Reason::hive_too_old()
            }
            HiveError::CapabilityMissing { capability, .. } => {
                // Map capability string to static str for feature_missing
                let cap_str = capability.as_str();
                Reason::feature_missing(cap_str)
            }
            HiveError::ConsentRequired => Reason::consent_needed(),
            HiveError::QuotaUnmeasurable { .. } => Reason::quota_unmeasurable(),
            HiveError::LoginExpired { which } => {
                let lt = match which.as_str() {
                    "github" => crate::reason::LoginType::Github,
                    "claude" => crate::reason::LoginType::Claude,
                    _ => crate::reason::LoginType::Github,
                };
                Reason::login_expired(lt)
            }
            HiveError::ModelNotAccepted { .. } => Reason::model_not_accepted(),
            HiveError::SetupIncomplete(_) => Reason::setup_incomplete(),
            HiveError::HivectlNotFound(_) => Reason::runtime_missing(),
            HiveError::HttpFailed(_) | HiveError::JsonParseFailed(_) => Reason::hive_unreachable(),
            HiveError::RedirectRefused { .. }
            | HiveError::HivectlFailed { .. }
            | HiveError::TokenLeaked
            | HiveError::AccessPending { .. }
            | HiveError::Address(_)
            | HiveError::Io(_)
            | HiveError::Other(_) => Reason::setup_incomplete(),
        }
    }
}
