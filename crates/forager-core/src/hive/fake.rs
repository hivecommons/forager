//! Fake hive client for unit tests.

use crate::hive::{
    Admission, Capabilities, Hive, HiveError, HiveListing, HiveRef, JoinedHive, RelayModel,
    RelayQuota, RelayStatus,
};
use crate::hive::openrouter::KeyCredit;
use crate::settings::RelayLimits;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

/// How long the fake hive holds a paused task, matching the default
/// `task_pause_max_hold_s` of docs/hive-changes/paused-state-and-hand-back.md.
const MAX_HOLD_SECONDS: u64 = 3600;

/// How long the relay repeats a quota reading in its status before it reads
/// the quota again (hive's `RELAY_QUOTA_STATUS_CACHE_MS`).
const STATUS_QUOTA_CACHE: std::time::Duration = std::time::Duration::from_secs(5);

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Scripted fake hive client for deterministic tests.
pub struct FakeHiveClient {
    /// Pre-recorded responses.
    inner: Arc<Mutex<FakeState>>,
}

#[derive(Clone)]
struct FakeState {
    capabilities: Capabilities,
    hives: Vec<HiveListing>,
    /// When set, the only address that answers `hubs_hives`.
    listing_hub: Option<String>,
    admissions: HashMap<String, Admission>, // key: "hive:tool:model:effort"
    joined_hive: Option<HiveRef>,
    /// hivectl's profiles, as `hives list` would show them.
    joined: Vec<JoinedHive>,
    /// Statuses the fake answers `relay status <name>` with, for named
    /// relays; a name without one gets the shared `relay_status`.
    named_relay_status: HashMap<String, RelayStatus>,
    /// Every `hives add --relay`, as (hive, relay name).
    relay_adds: Vec<(String, String)>,
    /// The (model, effort) of every `hives add --relay`, in the order of
    /// `relay_adds`.
    relay_add_models: Vec<(String, String)>,
    /// Every `hives remove`, by relay name.
    relay_removes: Vec<String>,
    relay_status: RelayStatus,
    /// The names `relay_status` was asked about, for test assertions.
    relay_status_names: Vec<String>,
    hive_version: Option<String>,
    /// Every `relay_start`, as the relay's name and the role it asked for.
    relay_starts: Vec<(String, Option<String>)>,
    /// The reserve of every relay start, in order.
    relay_start_reserves: Vec<u8>,
    /// The model and effort every `relay_start` was given, as (model,
    /// effort), in the order of `relay_starts`; `None` for a start that
    /// was given none.
    relay_start_models: Vec<Option<(String, String)>>,
    /// The AI tool of every relay start, in order.
    relay_start_tools: Vec<String>,
    /// The limits of every relay start, in order.
    relay_start_limits: Vec<RelayLimits>,
    relay_start_task_limits: Vec<Option<u32>>,
    tool_keys: Option<Arc<crate::keys::ToolKeys>>,
    key_credit: Option<KeyCredit>,
    relay_started: bool,
    free_memory_gb: Option<u64>,
    relay_paused: bool,
    github_signed_in: bool,
    should_fail: HashMap<String, HiveError>, // operation -> error
    /// An operation that fails for one relay only, as (operation, relay
    /// name) -> error: hivectl answers one relay and refuses another.
    should_fail_relay: HashMap<(String, String), HiveError>,
    /// How long an operation takes before it answers, as hivectl does when busy.
    delays: HashMap<String, std::time::Duration>,
    join_calls: usize,
    /// How many times `relay start` reached hivectl (for test assertions).
    relay_start_calls: usize,
    /// The relays hivectl's listing shows, by profile: a relay started — in
    /// Forager or outside it — appears there until it stops, the way
    /// `hivectl hives list` shows it.
    listed_relays: Vec<String>,
    /// The time spent in `wait`.
    waited: std::time::Duration,
    /// How many `wait` calls found the relay free to take a task.
    open_waits: usize,
    /// A quota reading that exists only once `waited` has reached the time.
    late_reading: Option<(std::time::Duration, RelayQuota)>,
    /// When the relay last read the quota for its status.
    quota_read_at: std::time::Duration,
    /// What the relay was last told: "drain", "pause", or "" for neither.
    directive: &'static str,
    /// When the contributor pauses the relay with hivectl while Forager
    /// waits for its first quota reading, as a time in `wait`.
    contributor_pause_at: Option<std::time::Duration>,
    /// How often the relay reads what hivectl was asked. Without it the relay
    /// does everything at once.
    control_poll: Option<std::time::Duration>,
    /// What hivectl was asked since the relay last read it, each with the name
    /// of the relay.
    unread: Vec<(fn(&mut FakeState, &str), String)>,
}

impl FakeState {
    /// Have the relay `name` do `change`: at once, or when it next reads what
    /// hivectl was asked.
    fn ask(&mut self, change: fn(&mut FakeState, &str), name: &str) {
        match self.control_poll {
            Some(_) => self.unread.push((change, name.to_string())),
            None => change(self, name),
        }
    }

    /// Let `how_long` pass. A relay that reads every so often what hivectl was
    /// asked does it when that time comes.
    fn pass(&mut self, how_long: std::time::Duration) {
        let end = self.waited + how_long;
        if let Some(next) = self.next_read().filter(|next| *next <= end) {
            self.waited = next;
            for (change, name) in std::mem::take(&mut self.unread) {
                change(self, &name);
            }
        }
        self.waited = end;
    }

    /// When the relay next reads what hivectl was asked.
    fn next_read(&self) -> Option<std::time::Duration> {
        let every = self.control_poll?.as_secs();
        Some(std::time::Duration::from_secs((self.waited.as_secs() / every + 1) * every))
    }

    /// End a pause and a drain, the way `hivectl relay resume` does.
    fn resume(&mut self, name: &str) {
        self.relay_paused = false;
        self.tell("");
        self.relay_status.status = "working".to_string();
        self.relay_status.idle_reason = None;
        if let Some(task) = self.relay_status.current_task.as_mut() {
            task.hold_deadline = None;
        }
        let named = self.named_relay_status.get_mut(name);
        if let Some(status) = named.filter(|status| status.status == "paused") {
            status.status = "working".to_string();
            status.idle_reason = None;
        }
    }

    /// Take no new task, the way `hivectl relay drain` does. Draining is
    /// idempotent, and a paused relay already takes no new work, so a drain
    /// leaves the pause in place.
    fn drain(&mut self, _name: &str) {
        self.tell("drain");
        if !self.relay_paused {
            self.relay_status.status = "draining".to_string();
        }
    }

    /// Tell the relay `directive`. A relay writes its status again only when
    /// that changes what it was told before, and then reads the quota again
    /// only when its last reading is old enough.
    fn tell(&mut self, directive: &'static str) {
        if self.directive == directive {
            return;
        }
        self.directive = directive;
        if self.waited < self.quota_read_at + STATUS_QUOTA_CACHE {
            return;
        }
        self.quota_read_at = self.waited;
        if let Some((exists_at, quota)) = &self.late_reading {
            if self.waited >= *exists_at {
                self.relay_status.quota = Some(quota.clone());
            }
        }
    }

    /// Pause the relay the way `hivectl relay pause` does, whether Forager
    /// or the contributor asks for it. The hive holds a paused task for up
    /// to an hour by default
    /// (docs/hive-changes/paused-state-and-hand-back.md), so the task
    /// carries a hold deadline an hour out.
    fn pause(&mut self) {
        self.relay_paused = true;
        self.tell("pause");
        let mut status = self.relay_status.clone();
        status.status = "paused".to_string();
        status.idle_reason = Some("user_paused".to_string());
        if let Some(task) = status.current_task.as_mut() {
            task.hold_deadline = Some(crate::service::relay::unix_rfc3339(
                unix_now() + MAX_HOLD_SECONDS,
            ));
        }
        self.relay_status = status;
    }
}

impl Default for FakeState {
    fn default() -> Self {
        Self {
            capabilities: Capabilities {
                hivectl_relay_control: true,
                hivectl_relay_pause: true,
                hivectl_relay_copies: true,
                hivectl_set_ai_tool: false,
                hivectl_relay_intake: false,
                hivectl_json_output: true,
                hivectl_relays_in_list: true,
                hivectl_version_caps: true,
                hivectl_github_signin: true,
                profiles_schema_policy: true,
                hive_paused_state: true,
                hive_max_hold_minutes: Some(60),
                hive_hand_back: true,
                hive_login_hold: true,
                hive_quota_hold: true,
                hub_descriptions: true,
                registering_client: true,
                fake_hub_fixture: true,
                claude_signin_in_container: true,
            },
            hives: vec![
                HiveListing {
                    name: "test-hive".to_string(),
                    description: Some("A test hive".to_string()),
                    open_work: Some(5),
                    ..HiveListing::default()
                },
                HiveListing {
                    name: "empty-hive".to_string(),
                    description: Some("No work here".to_string()),
                    open_work: Some(0),
                    ..HiveListing::default()
                },
            ],
            listing_hub: None,
            admissions: HashMap::new(),
            joined_hive: None,
            joined: Vec::new(),
            named_relay_status: HashMap::new(),
            relay_adds: Vec::new(),
            relay_add_models: Vec::new(),
            relay_removes: Vec::new(),
            relay_status: RelayStatus {
                hive: "test-hive".to_string(),
                status: "ready".to_string(),
                readiness: HashMap::new(),
                idle_reason: Some("no_work".to_string()),
                login: None,
                current_task: None,
                isolation: Some("podman".to_string()),
                version: Some("1.0.0".to_string()),
                quota: Some(RelayQuota {
                    source: "automatic".to_string(),
                    state: None,
                    cause: None,
                    left_percent: Some(80),
                    reserve_percent: Some(20),
                    reset_seconds: None,
                    tool: Some("claude".to_string()),
                }),
                tasks: None,
                beside: Vec::new(),
                intake_stopped: false,
            },
            hive_version: Some("1.2.0".to_string()),
            relay_status_names: Vec::new(),
            relay_starts: Vec::new(),
            relay_start_reserves: Vec::new(),
            relay_start_models: Vec::new(),
            relay_start_tools: Vec::new(),
            tool_keys: None,
            key_credit: None,
            relay_start_limits: Vec::new(),
            relay_start_task_limits: Vec::new(),
            relay_started: false,
            free_memory_gb: None,
            relay_paused: false,
            github_signed_in: false,
            should_fail: HashMap::new(),
            should_fail_relay: HashMap::new(),
            delays: HashMap::new(),
            join_calls: 0,
            relay_start_calls: 0,
            listed_relays: Vec::new(),
            waited: std::time::Duration::ZERO,
            open_waits: 0,
            late_reading: None,
            quota_read_at: std::time::Duration::ZERO,
            directive: "",
            contributor_pause_at: None,
            control_poll: None,
            unread: Vec::new(),
        }
    }
}

impl FakeHiveClient {
    /// Create a new fake client with default responses.
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(FakeState::default())),
        }
    }

    /// Keep the keys and addresses of AI tools in `keys`.
    pub fn set_tool_keys(&self, keys: Arc<crate::keys::ToolKeys>) {
        self.inner.lock().unwrap().tool_keys = Some(keys);
    }

    /// What OpenRouter says of the saved key; `None` when it cannot be read.
    pub fn set_key_credit(&self, credit: Option<KeyCredit>) {
        self.inner.lock().unwrap().key_credit = credit;
    }

    /// Create a fake client with minimal capabilities (for testing fallbacks).
    pub fn minimal() -> Self {
        let mut state = FakeState::default();
        state.capabilities = Capabilities::default();
        state.capabilities.hivectl_version_caps = true;
        state.capabilities.hivectl_github_signin = true;
        state.capabilities.profiles_schema_policy = true;

        Self {
            inner: Arc::new(Mutex::new(state)),
        }
    }

    /// Create a fake client with old hivectl (for testing version rejection).
    pub fn old_hivectl() -> Self {
        let mut state = FakeState::default();
        state.capabilities.hivectl_version_caps = false;
        state.capabilities.hivectl_github_signin = false;
        state.capabilities.profiles_schema_policy = false;

        Self {
            inner: Arc::new(Mutex::new(state)),
        }
    }

    /// Set capabilities.
    pub fn set_capabilities(&self, caps: Capabilities) {
        self.inner.lock().unwrap().capabilities = caps;
    }

    /// Set hive listings.
    pub fn set_hives(&self, hives: Vec<HiveListing>) {
        self.inner.lock().unwrap().hives = hives;
    }

    /// Answer `hubs_hives` only for `hub`. Any other address gets an error,
    /// as a hive does when it is asked for a hub's list.
    pub fn set_listing_hub(&self, hub: &str) {
        self.inner.lock().unwrap().listing_hub = Some(hub.to_string());
    }

    /// Set admission response for a specific check.
    pub fn set_admission(&self, hive: &str, tool: &str, model: &str, effort: &str, admission: Admission) {
        let key = format!("{}:{}:{}:{}", hive, tool, model, effort);
        self.inner.lock().unwrap().admissions.insert(key, admission);
    }

    /// Set relay status.
    pub fn set_relay_status(&self, status: RelayStatus) {
        self.inner.lock().unwrap().relay_status = status;
    }

    /// Set the version the joined hive reports.
    pub fn set_hive_version(&self, version: Option<&str>) {
        self.inner.lock().unwrap().hive_version = version.map(str::to_string);
    }

    /// Set whether relay is started.
    pub fn set_relay_started(&self, started: bool) {
        self.inner.lock().unwrap().relay_started = started;
    }

    /// Set whether relay is paused.
    pub fn set_relay_paused(&self, paused: bool) {
        self.inner.lock().unwrap().relay_paused = paused;
    }

    /// Make an operation fail with a specific error.
    pub fn set_fail(&self, operation: &str, error: HiveError) {
        self.inner.lock().unwrap().should_fail.insert(operation.to_string(), error);
    }

    /// Let an operation made to fail with [`Self::set_fail`] succeed again.
    pub fn clear_fail(&self, operation: &str) {
        self.inner.lock().unwrap().should_fail.remove(operation);
    }

    /// Make an operation fail with a specific error, but only for the relay
    /// named `name`: hivectl refuses one relay while it answers another.
    pub fn set_fail_relay(&self, operation: &str, name: &str, error: HiveError) {
        self.inner
            .lock()
            .unwrap()
            .should_fail_relay
            .insert((operation.to_string(), name.to_string()), error);
    }

    /// Let an operation made to fail for the relay named `name` with
    /// [`Self::set_fail_relay`] succeed again.
    pub fn clear_fail_relay(&self, operation: &str, name: &str) {
        self.inner
            .lock()
            .unwrap()
            .should_fail_relay
            .remove(&(operation.to_string(), name.to_string()));
    }

    /// Make an operation take `delay` before it answers (`Duration::ZERO`
    /// clears it). Only `relay_status`, `relay_start` and `free_memory_gb` honour
    /// it so far.
    pub fn set_delay(&self, operation: &str, delay: std::time::Duration) {
        self.inner.lock().unwrap().delays.insert(operation.to_string(), delay);
    }

    /// Replace hivectl's profiles, as changing them outside Forager does.
    pub fn set_joined(&self, joined: Vec<JoinedHive>) {
        self.inner.lock().unwrap().joined = joined;
    }

    /// Give a joined hive another address, as `hivectl hives` can.
    pub fn move_joined_externally(&self, name: &str, hub: &str) {
        let mut state = self.inner.lock().unwrap();
        let joined = state.joined.iter_mut().find(|j| j.name == name);
        joined.expect("a joined hive").hub = hub.to_string();
    }

    /// Add a profile the way `hivectl hives add` run outside Forager would.
    pub fn add_joined_externally(&self, name: &str, hub: &str) {
        self.inner.lock().unwrap().joined.push(JoinedHive {
            name: name.to_string(),
            hub: hub.to_string(),
            active: false,
            disabled: false,
            own_tools: Vec::new(),
            relays: Vec::new(),
            relay_tools: HashMap::new(),
            relay_models: HashMap::new(),
        });
    }

    /// Mark `name` the profile the relay asks for work first, the way
    /// hivectl answers `hives list` for the hive it would ask: one profile
    /// is active, wherever it sits in the list.
    pub fn set_active_profile(&self, name: &str) {
        let mut state = self.inner.lock().unwrap();
        for joined in state.joined.iter_mut() {
            joined.active = joined.name.eq_ignore_ascii_case(name);
        }
    }

    /// Start a relay outside Forager, the way `hivectl relay start` run by
    /// hand — or by a Forager service that then died — leaves one running
    /// for a profile: it appears in hivectl's listing and takes work, with
    /// nobody supervising it.
    pub fn start_relay_externally(&self, profile: &str) {
        let mut state = self.inner.lock().unwrap();
        state.relay_started = true;
        state.listed_relays.push(profile.to_string());
        let mut status = state.relay_status.clone();
        status.status = "ready".to_string();
        state.relay_status = status;
    }

    /// Remove a profile the way `hivectl hives remove` run outside Forager would.
    pub fn remove_joined_externally(&self, name: &str) {
        self.inner.lock().unwrap().joined.retain(|j| j.name != name);
    }

    /// Set the status `relay status <name>` answers with, so a named relay
    /// reports its own state instead of the shared one.
    pub fn set_named_relay_status(&self, name: &str, status: RelayStatus) {
        self.inner
            .lock()
            .unwrap()
            .named_relay_status
            .insert(name.to_string(), status);
    }

    /// The status `relay status <name>` answers with (for assertions).
    pub fn named_relay_status(&self, name: &str) -> Option<RelayStatus> {
        self.inner
            .lock()
            .unwrap()
            .named_relay_status
            .get(name)
            .cloned()
    }

    /// Every `hives add --relay`, as (hive, relay name), in order.
    pub fn relay_adds(&self) -> Vec<(String, String)> {
        self.inner.lock().unwrap().relay_adds.clone()
    }

    /// The (model, effort) every `hives add --relay` was given, in the
    /// order of [`Self::relay_adds`].
    pub fn relay_add_models(&self) -> Vec<(String, String)> {
        self.inner.lock().unwrap().relay_add_models.clone()
    }

    /// Every `hives remove`, by relay name, in order.
    pub fn relay_removes(&self) -> Vec<String> {
        self.inner.lock().unwrap().relay_removes.clone()
    }

    /// How many times `join` reached hivectl (for test assertions).
    pub fn join_calls(&self) -> usize {
        self.inner.lock().unwrap().join_calls
    }

    /// How many times `relay start` reached hivectl (for test assertions).
    pub fn relay_start_calls(&self) -> usize {
        self.inner.lock().unwrap().relay_start_calls
    }

    /// Start with no quota reading, as a relay does before its publisher has
    /// written one, and let `quota` exist once `after` has been waited.
    pub fn set_late_reading(&self, after: std::time::Duration, quota: RelayQuota) {
        let mut state = self.inner.lock().unwrap();
        state.relay_status.quota = Some(RelayQuota {
            source: "automatic".to_string(),
            ..RelayQuota::default()
        });
        state.late_reading = Some((after, quota));
    }

    /// Have the relay read what hivectl was asked only every `every` (whole
    /// seconds), as hive's relay does every 2 s: `relay resume` and `relay
    /// drain` answer at once, and the status shows it later. The time passes in
    /// `wait`, and in `relay pause`, which waits for the relay.
    pub fn set_control_poll(&self, every: std::time::Duration) {
        self.inner.lock().unwrap().control_poll = Some(every);
    }

    /// The time spent in `wait` (for test assertions).
    pub fn waited(&self) -> std::time::Duration {
        self.inner.lock().unwrap().waited
    }

    /// Have the contributor pause the relay with hivectl once `wait` has
    /// reached `at`, the way a pause made by hand does while Forager waits
    /// for the relay's first quota reading.
    pub fn set_contributor_pause_during_wait(&self, at: std::time::Duration) {
        self.inner.lock().unwrap().contributor_pause_at = Some(at);
    }

    /// How many `wait` calls found the relay free to take a task, neither
    /// drained nor paused (for test assertions).
    pub fn open_waits(&self) -> usize {
        self.inner.lock().unwrap().open_waits
    }

    /// Get the current relay status (for test assertions).
    pub fn get_relay_status(&self) -> RelayStatus {
        self.inner.lock().unwrap().relay_status.clone()
    }

    /// The names `relay status` was asked about, in order (for test
    /// assertions).
    pub fn relay_status_names(&self) -> Vec<String> {
        self.inner.lock().unwrap().relay_status_names.clone()
    }

    /// Every relay start so far, as the relay's name and the role it
    /// asked for (for test assertions).
    pub fn relay_starts(&self) -> Vec<(String, Option<String>)> {
        self.inner.lock().unwrap().relay_starts.clone()
    }

    /// The reserve every relay start so far was given, in percent, in the
    /// order of [`Self::relay_starts`] (for test assertions).
    pub fn relay_start_reserves(&self) -> Vec<u8> {
        self.inner.lock().unwrap().relay_start_reserves.clone()
    }

    /// The model and effort every relay start so far was given, as (model,
    /// effort), in the order of [`Self::relay_starts`]; `None` for a start
    /// that was given none (for test assertions).
    pub fn relay_start_models(&self) -> Vec<Option<(String, String)>> {
        self.inner.lock().unwrap().relay_start_models.clone()
    }

    /// The AI tool every relay start so far was for, in the order of
    /// [`Self::relay_starts`] (for test assertions).
    pub fn relay_start_tools(&self) -> Vec<String> {
        self.inner.lock().unwrap().relay_start_tools.clone()
    }

    /// The limits every relay start so far was given (for test assertions).
    pub fn relay_start_limits(&self) -> Vec<RelayLimits> {
        self.inner.lock().unwrap().relay_start_limits.clone()
    }

    /// The number of new tasks every relay start so far was limited to, in
    /// the order of [`Self::relay_starts`] (for test assertions).
    pub fn relay_start_task_limits(&self) -> Vec<Option<u32>> {
        self.inner.lock().unwrap().relay_start_task_limits.clone()
    }

    /// Set the memory this computer has free, in GB.
    pub fn set_free_memory_gb(&self, free: u64) {
        self.inner.lock().unwrap().free_memory_gb = Some(free);
    }

    /// Check if relay was started.
    pub fn is_relay_started(&self) -> bool {
        self.inner.lock().unwrap().relay_started
    }

    /// Check if relay is paused.
    pub fn is_relay_paused(&self) -> bool {
        self.inner.lock().unwrap().relay_paused
    }

    /// Check if a GitHub sign-in succeeded.
    pub fn is_github_signed_in(&self) -> bool {
        self.inner.lock().unwrap().github_signed_in
    }
}

impl Default for FakeHiveClient {
    fn default() -> Self {
        Self::new()
    }
}

fn saved_model(model: RelayModel<'_>) -> crate::settings::SavedModel {
    crate::settings::SavedModel {
        model: model.model.to_string(),
        effort: model.effort.to_string(),
    }
}

impl Hive for FakeHiveClient {
    fn key_credit(&self, tool: &str) -> Option<KeyCredit> {
        let credit = self.inner.lock().unwrap().key_credit;
        credit.filter(|_| tool == crate::hive::openrouter::TOOL)
    }

    fn tool_keys(&self) -> Option<Arc<crate::keys::ToolKeys>> {
        self.inner.lock().unwrap().tool_keys.clone()
    }

    fn capabilities(&self) -> Result<Capabilities, HiveError> {
        if let Some(err) = self.inner.lock().unwrap().should_fail.get("capabilities") {
            return Err(err.clone());
        }
        Ok(self.inner.lock().unwrap().capabilities.clone())
    }

    fn hubs_hives(&self, hub: &str) -> Result<Vec<HiveListing>, HiveError> {
        if let Some(err) = self.inner.lock().unwrap().should_fail.get("hubs_hives") {
            return Err(err.clone());
        }
        let state = self.inner.lock().unwrap();
        if state.listing_hub.as_deref().is_some_and(|only| only != hub) {
            return Err(HiveError::HttpFailed(format!("{hub} has no hive list: HTTP 404")));
        }
        Ok(state.hives.clone())
    }

    fn check_model(
        &self,
        hive: &str,
        tool: &str,
        model: &str,
        effort: &str,
    ) -> Result<Admission, HiveError> {
        if let Some(err) = self.inner.lock().unwrap().should_fail.get("check_model") {
            return Err(err.clone());
        }

        let key = format!("{}:{}:{}:{}", hive, tool, model, effort);
        if let Some(admission) = self.inner.lock().unwrap().admissions.get(&key) {
            return Ok(admission.clone());
        }

        // Default: allow claude with sonnet model
        if tool == "claude" && model.contains("sonnet") {
            return Ok(Admission {
                allowed: true,
                reason: None,
                accepted_models: vec!["claude-3-5-sonnet".to_string()],
                min_effort: Some("medium".to_string()),
                ..Admission::default()
            });
        }

        Ok(Admission {
            allowed: false,
            reason: Some("model not accepted".to_string()),
            accepted_models: vec!["claude-3-5-sonnet".to_string()],
            min_effort: Some("medium".to_string()),
            ..Admission::default()
        })
    }

    fn join(&self, hub: &str, hive: &str) -> Result<HiveRef, HiveError> {
        if let Some(err) = self.inner.lock().unwrap().should_fail.get("join") {
            return Err(err.clone());
        }

        let hive_ref = HiveRef {
            hub_url: hub.to_string(),
            hive_name: hive.to_string(),
            description: Some("A test hive".to_string()),
            open_work_count: 5,
        };

        let mut state = self.inner.lock().unwrap();
        state.join_calls += 1;
        state.joined_hive = Some(hive_ref.clone());
        if !state.joined.iter().any(|j| j.name == hive) {
            let first = state.joined.is_empty();
            state.joined.push(JoinedHive {
                name: hive.to_string(),
                hub: hub.to_string(),
                active: first,
                disabled: false,
                own_tools: Vec::new(),
                relays: Vec::new(),
                relay_tools: HashMap::new(),
                relay_models: HashMap::new(),
            });
        }
        Ok(hive_ref)
    }

    fn joined_hives(&self) -> Result<Vec<JoinedHive>, HiveError> {
        if let Some(err) = self.inner.lock().unwrap().should_fail.get("joined_hives") {
            return Err(err.clone());
        }
        let state = self.inner.lock().unwrap();
        Ok(state.joined.clone())
    }

    fn hive_version(&self, _hive: &str) -> Result<Option<String>, HiveError> {
        if let Some(err) = self.inner.lock().unwrap().should_fail.get("hive_version") {
            return Err(err.clone());
        }
        Ok(self.inner.lock().unwrap().hive_version.clone())
    }

    fn relay_start(
        &self,
        profile: &str,
        reserve_percent: u8,
        role: Option<&str>,
        model: Option<RelayModel<'_>>,
    ) -> Result<(), HiveError> {
        self.relay_start_with_tool(profile, reserve_percent, role, "claude", model, None)
    }

    fn with_limits(&self, limits: RelayLimits) -> Option<Arc<dyn Hive>> {
        self.inner.lock().unwrap().relay_start_limits.push(limits);
        None
    }

    fn relay_start_with_tool(
        &self,
        profile: &str,
        reserve_percent: u8,
        role: Option<&str>,
        tool: &str,
        model: Option<RelayModel<'_>>,
        max_new_tasks: Option<u32>,
    ) -> Result<(), HiveError> {
        self.inner.lock().unwrap().relay_start_task_limits.push(max_new_tasks);
        self.inner.lock().unwrap().relay_start_tools.push(tool.to_string());
        self.inner.lock().unwrap().relay_start_models.push(
            model.map(|given| (given.model.to_string(), given.effort.to_string())),
        );
        self.inner.lock().unwrap().relay_start_reserves.push(reserve_percent);
        self.inner
            .lock()
            .unwrap()
            .relay_starts
            .push((profile.to_string(), role.map(str::to_string)));
        let delay = self.inner.lock().unwrap().delays.get("relay_start").copied();
        std::thread::sleep(delay.unwrap_or_default());
        if let Some(err) = self.inner.lock().unwrap().should_fail.get("relay_start") {
            return Err(err.clone());
        }

        let mut state = self.inner.lock().unwrap();
        state.relay_started = true;
        state.relay_start_calls += 1;
        // hivectl's listing shows the relay from now on.
        state.listed_relays.push(profile.to_string());
        let mut status = state.relay_status.clone();
        status.status = "ready".to_string();
        state.relay_status = status;
        Ok(())
    }

    fn relay_status(&self, name: &str) -> Result<RelayStatus, HiveError> {
        // Sleep without the lock, so a slow read does not stall the fake's
        // other operations.
        let delay = self.inner.lock().unwrap().delays.get("relay_status").copied();
        if let Some(delay) = delay {
            std::thread::sleep(delay);
        }
        let mut state = self.inner.lock().unwrap();
        if let Some(err) = state.should_fail.get("relay_status") {
            return Err(err.clone());
        }
        state.relay_status_names.push(name.to_string());
        let mut status = state
            .named_relay_status
            .get(name)
            .cloned()
            .unwrap_or_else(|| state.relay_status.clone());
        // hivectl reports `stopped` for a relay that is not running, whether
        // or not one ever ran: only the names still running answer otherwise.
        if !state
            .listed_relays
            .iter()
            .any(|relay| relay.eq_ignore_ascii_case(name))
        {
            status.status = "stopped".to_string();
        }
        // It says `draining` only while a drained relay finishes a task.
        if status.status == "draining" && status.current_task.is_none() {
            status.status = "idle".to_string();
            status.idle_reason = Some("drained".to_string());
        }
        Ok(status)
    }

    fn relay_pause(&self, name: &str) -> Result<(), HiveError> {
        let mut state = self.inner.lock().unwrap();
        if let Some(err) = state.should_fail.get("relay_pause") {
            return Err(err.clone());
        }

        if let Some(next) = state.next_read() {
            let until = next - state.waited;
            state.pass(until);
        }
        state.pause();
        if let Some(status) = state.named_relay_status.get_mut(name) {
            status.status = "paused".to_string();
            status.idle_reason = Some("user_paused".to_string());
        }
        Ok(())
    }

    fn relay_resume(&self, name: &str) -> Result<(), HiveError> {
        let mut state = self.inner.lock().unwrap();
        if let Some(err) = state.should_fail.get("relay_resume") {
            return Err(err.clone());
        }
        if let Some(err) = state
            .should_fail_relay
            .get(&("relay_resume".to_string(), name.to_string()))
        {
            return Err(err.clone());
        }

        state.ask(FakeState::resume, name);
        Ok(())
    }

    fn relay_drain(&self, name: &str) -> Result<(), HiveError> {
        let mut state = self.inner.lock().unwrap();
        if let Some(err) = state.should_fail.get("relay_drain") {
            return Err(err.clone());
        }

        state.ask(FakeState::drain, name);
        Ok(())
    }

    fn relay_hand_back(&self, name: &str) -> Result<(), HiveError> {
        if let Some(err) = self.inner.lock().unwrap().should_fail.get("relay_hand_back") {
            return Err(err.clone());
        }

        let mut state = self.inner.lock().unwrap();
        // The relay stops, so hivectl's listing no longer shows it.
        state
            .listed_relays
            .retain(|relay| !relay.eq_ignore_ascii_case(name));
        let mut status = state.relay_status.clone();
        status.status = "stopped".to_string();
        status.current_task = None;
        status.idle_reason = Some("handed_back".to_string());
        state.relay_status = status;
        Ok(())
    }

    fn relay_stop(&self, name: &str) -> Result<(), HiveError> {
        if let Some(err) = self.inner.lock().unwrap().should_fail.get("relay_stop") {
            return Err(err.clone());
        }

        let mut state = self.inner.lock().unwrap();
        // The relay stops, so hivectl's listing no longer shows it.
        state
            .listed_relays
            .retain(|relay| !relay.eq_ignore_ascii_case(name));
        let mut status = state.relay_status.clone();
        status.status = "stopped".to_string();
        state.relay_status = status;
        Ok(())
    }

    fn hive_add_relay(
        &self,
        hive: &str,
        name: &str,
        tool: &str,
        model: RelayModel<'_>,
    ) -> Result<(), HiveError> {
        let mut state = self.inner.lock().unwrap();
        if let Some(err) = state.should_fail.get("hive_add_relay") {
            return Err(err.clone());
        }
        state.relay_adds.push((hive.to_string(), name.to_string()));
        state
            .relay_add_models
            .push((model.model.to_string(), model.effort.to_string()));
        match state.joined.iter_mut().find(|j| j.name == hive) {
            Some(joined) if !joined.relays.iter().any(|r| r == name) => {
                joined.relays.push(name.to_string());
                // hivectl saves its own name for the tool, which several tools
                // can share, and `hives list` is read back from that.
                let saved = crate::tools::name_of_backend(crate::tools::backend_of(tool));
                joined.relay_tools.insert(name.to_string(), saved.to_string());
                joined.relay_models.insert(name.to_string(), saved_model(model));
                Ok(())
            }
            Some(_) => Err(HiveError::Other(format!(
                "a relay named {name} is already saved for {hive}"
            ))),
            None => Err(HiveError::Other(format!(
                "{hive} is not one of your hives in hivectl"
            ))),
        }
    }

    fn free_memory_gb(&self) -> Option<u64> {
        let delay = self.inner.lock().unwrap().delays.get("free_memory_gb").copied();
        std::thread::sleep(delay.unwrap_or_default());
        self.inner.lock().unwrap().free_memory_gb
    }

    /// Save `tool` on the hive's own profile, as `hivectl hives set` does, or
    /// with none clear it. Refused, as by an older hivectl, without
    /// `hivectl_set_ai_tool`.
    fn hive_set_ai_tool(&self, name: &str, tool: Option<&str>) -> Result<(), HiveError> {
        let mut state = self.inner.lock().unwrap();
        if let Some(err) = state.should_fail.get("hive_set_ai_tool") {
            return Err(err.clone());
        }
        if !state.capabilities.hivectl_set_ai_tool {
            return Err(HiveError::CapabilityMissing {
                capability: "hives.set_ai_tool".to_string(),
                fallback: "choose the saved tool or add a relay for another tool".to_string(),
            });
        }
        let Some(joined) = state.joined.iter_mut().find(|j| j.name == name) else {
            return Err(HiveError::Other(format!("no hive named {name} is saved")));
        };
        joined.own_tools = tool.map(|tool| vec![tool.to_string()]).unwrap_or_default();
        Ok(())
    }

    fn hive_edit_relay(&self, name: &str, _tool: &str, model: RelayModel<'_>) -> Result<(), HiveError> {
        let mut state = self.inner.lock().unwrap();
        if let Some(err) = state.should_fail.get("hive_edit_relay") {
            return Err(err.clone());
        }
        let joined = state.joined.iter_mut().find(|j| j.relays.iter().any(|r| r == name));
        let Some(joined) = joined else {
            return Err(HiveError::Other(format!("no relay named {name} is saved")));
        };
        joined.relay_models.insert(name.to_string(), saved_model(model));
        Ok(())
    }

    fn hive_remove_relay(&self, name: &str) -> Result<(), HiveError> {
        let mut state = self.inner.lock().unwrap();
        if let Some(err) = state.should_fail.get("hive_remove_relay") {
            return Err(err.clone());
        }
        let saved = state
            .joined
            .iter_mut()
            .find_map(|joined| {
                joined.relays.iter().any(|r| r == name).then(|| {
                    joined.relays.retain(|r| r != name);
                    joined.relay_tools.remove(name);
                    joined.relay_models.remove(name);
                })
            })
            .is_some();
        state.relay_removes.push(name.to_string());
        if saved {
            state.named_relay_status.remove(name);
            Ok(())
        } else {
            Err(HiveError::Other(format!(
                "no relay named {name} is saved"
            )))
        }
    }

    fn github_sign_in(&self, _token: &str) -> Result<(), HiveError> {
        if let Some(err) = self.inner.lock().unwrap().should_fail.get("github_sign_in") {
            return Err(err.clone());
        }

        self.inner.lock().unwrap().github_signed_in = true;
        Ok(())
    }

    fn wait(&self, how_long: std::time::Duration) {
        let mut state = self.inner.lock().unwrap();
        state.pass(how_long);
        // A pause the contributor makes with hivectl while Forager waits:
        // it stands beside whatever Forager asked for, and only Resume
        // undoes it.
        if let Some(at) = state.contributor_pause_at
            && state.waited >= at
            && !state.relay_paused
        {
            state.pause();
        }
        if state.directive.is_empty() {
            state.open_waits += 1;
        }
    }

    fn now(&self) -> std::time::Instant {
        std::time::Instant::now() + self.waited()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hive::HiveError;

    #[test]
    fn fake_client_default_capabilities() {
        let client = FakeHiveClient::new();
        let caps = client.capabilities().unwrap();
        assert!(caps.hivectl_relay_control);
        assert!(caps.hivectl_relay_pause);
        assert!(caps.hive_paused_state);
        assert!(caps.meets_minimum());
    }

    #[test]
    fn fake_client_minimal_capabilities() {
        let client = FakeHiveClient::minimal();
        let caps = client.capabilities().unwrap();
        assert!(!caps.hivectl_relay_control);
        assert!(!caps.hivectl_relay_pause);
        assert!(!caps.hive_paused_state);
        assert!(!caps.meets_minimum());
    }

    #[test]
    fn fake_client_old_hivectl() {
        let client = FakeHiveClient::old_hivectl();
        let caps = client.capabilities().unwrap();
        assert!(!caps.hivectl_version_caps);
        assert!(!caps.meets_minimum());
    }

    #[test]
    fn fake_client_hive_listings() {
        let client = FakeHiveClient::new();
        let hives = client.hubs_hives("https://hub.example.com").unwrap();
        assert_eq!(hives.len(), 2);
        assert_eq!(hives[0].name, "test-hive");
        assert_eq!(hives[0].open_work, Some(5));
        assert_eq!(hives[1].name, "empty-hive");
        assert_eq!(hives[1].open_work, Some(0));
    }

    #[test]
    fn fake_client_model_check_allowed() {
        let client = FakeHiveClient::new();
        let admission = client
            .check_model("test-hive", "claude", "claude-3-5-sonnet", "medium")
            .unwrap();
        assert!(admission.allowed);
    }

    #[test]
    fn fake_client_model_check_denied() {
        let client = FakeHiveClient::new();
        let admission = client
            .check_model("test-hive", "claude", "unknown-model", "medium")
            .unwrap();
        assert!(!admission.allowed);
    }

    #[test]
    fn fake_client_custom_admission() {
        let client = FakeHiveClient::new();
        client.set_admission(
            "test-hive",
            "claude",
            "custom-model",
            "high",
            Admission {
                allowed: true,
                reason: None,
                accepted_models: vec!["custom-model".to_string()],
                min_effort: Some("high".to_string()),
                ..Admission::default()
            },
        );
        let admission = client
            .check_model("test-hive", "claude", "custom-model", "high")
            .unwrap();
        assert!(admission.allowed);
        assert_eq!(admission.accepted_models, vec!["custom-model"]);
    }

    #[test]
    fn fake_client_join() {
        let client = FakeHiveClient::new();
        let hive_ref = client.join("https://hub.example.com", "test-hive").unwrap();
        assert_eq!(hive_ref.hive_name, "test-hive");
        assert_eq!(hive_ref.hub_url, "https://hub.example.com");
    }

    #[test]
    fn fake_client_relay_lifecycle() {
        let client = FakeHiveClient::new();

        // Start
        client.relay_start("default", 20, None, None).unwrap();
        assert!(client.is_relay_started());

        let status = client.relay_status("default").unwrap();
        assert_eq!(status.status, "ready");

        // Pause: a task in flight is frozen with a hold deadline.
        let mut status = client.get_relay_status();
        status.current_task = Some(crate::hive::RelayTask {
            repository: "owner/repo".into(),
            issue_or_pr: "#7".into(),
            started_at: "2026-12-16T10:00:00Z".into(),
            hold_deadline: None,
        });
        client.set_relay_status(status);
        client.relay_pause("default").unwrap();
        assert!(client.is_relay_paused());
        let status = client.relay_status("default").unwrap();
        assert_eq!(status.status, "paused");
        assert!(
            status
                .current_task
                .as_ref()
                .and_then(|t| t.hold_deadline.as_deref())
                .is_some()
        );

        // Resume: the same task continues without a hold deadline.
        client.relay_resume("default").unwrap();
        assert!(!client.is_relay_paused());
        let status = client.relay_status("default").unwrap();
        assert_eq!(status.status, "working");
        assert_eq!(
            status
                .current_task
                .as_ref()
                .and_then(|t| t.hold_deadline.as_deref()),
            None
        );

        // Drain
        client.relay_drain("default").unwrap();
        let status = client.relay_status("default").unwrap();
        assert_eq!(status.status, "draining");

        // Hand back
        client.relay_hand_back("default").unwrap();
        let status = client.relay_status("default").unwrap();
        assert_eq!(status.status, "stopped");
        assert_eq!(status.idle_reason, Some("handed_back".to_string()));
    }

    #[test]
    fn fake_client_failure_injection() {
        let client = FakeHiveClient::new();
        client.set_fail("relay_start", HiveError::HivectlFailed {
            command: "relay start".to_string(),
            code: 1,
            stderr: "simulated failure".to_string(),
        });

        let result = client.relay_start("default", 20, None, None);
        assert!(result.is_err());
    }

    #[test]
    fn fake_client_github_signin() {
        let client = FakeHiveClient::new();
        assert!(!client.is_github_signed_in());
        client.github_sign_in("fake-token").unwrap();
        assert!(client.is_github_signed_in());
    }

    #[test]
    fn fake_client_failed_github_signin_stays_signed_out() {
        let client = FakeHiveClient::new();
        client.set_fail("github_sign_in", HiveError::HivectlFailed {
            command: "auth login".to_string(),
            code: 1,
            stderr: "simulated failure".to_string(),
        });

        assert!(client.github_sign_in("fake-token").is_err());
        assert!(!client.is_github_signed_in());
    }

    #[test]
    fn a_started_relay_reports_running_until_it_stops() {
        let client = FakeHiveClient::new();
        client.join("https://hub.example.com", "bees").unwrap();
        // Before any relay runs, hivectl reports none: a profile with no
        // relay answers `stopped`, not the status another relay left behind.
        assert_eq!(client.relay_status("bees").unwrap().status, "stopped");
        client.start_relay_externally("bees");
        assert_eq!(client.relay_status("bees").unwrap().status, "ready");
        assert_eq!(client.relay_status("other").unwrap().status, "stopped");

        client.relay_stop("bees").unwrap();
        assert_eq!(client.relay_status("bees").unwrap().status, "stopped");
    }
}
