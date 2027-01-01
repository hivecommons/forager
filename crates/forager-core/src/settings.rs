//! Forager's own settings (not shared with hivectl).

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

/// Persistent settings for Forager.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Settings {
    /// Whether to start the service at user login.
    pub start_at_login: bool,

    /// Percentage of AI quota to reserve for the user (0-100). A file value
    /// above 100 is read as 100, see [`parse_settings`].
    pub quota_reserve_percent: u8,

    /// The AI tool Forager lends, one of [`crate::tools::TOOLS`]. Not written
    /// while it is the default, so the file stays as it was before there was
    /// a choice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,

    /// The AI tool a hive has of its own: hive name -> tool. A hive without
    /// one has `tool`.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub hive_tools: HashMap<String, String>,

    /// After how many new tasks a relay ends, for an AI tool whose usage hive
    /// cannot read: tool -> tasks, 0 for no limit. A tool without an entry
    /// has [`DEFAULT_TASK_LIMIT`].
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub task_limits: HashMap<String, u32>,

    /// The AI tool of each named relay whose tool shares hivectl's name for it
    /// with another one: relay name in lower case -> tool. hivectl has the
    /// tool of every other relay.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub relay_tools: HashMap<String, String>,

    /// The contributor's agreement to the consent statement, once for every
    /// hive and AI tool.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consent: Option<Consent>,

    /// Agreements earlier versions recorded, "hive/tool" -> given. Kept for
    /// going back to one of them. They were for one hive, so they do not
    /// count as the agreement above.
    #[serde(default)]
    pub consent_records: HashMap<String, bool>,

    /// The hives whose address without encryption the contributor accepted:
    /// hive -> that address, as [`crate::hive::address::HiveAddress::base`]
    /// writes it. A hive that moves to another one is asked about again.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub http_accepted: HashMap<String, String>,

    /// Last known hive capabilities (for offline display).
    #[serde(default)]
    pub cached_capabilities: HashMap<String, CachedCapabilities>,

    /// The agent role each relay asks its hive for: relay name (the
    /// hivectl profile or named relay it runs for) -> role. A relay without
    /// an entry asks for no role and takes general work.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub relay_roles: HashMap<String, String>,

    /// The model and effort each relay is started with: relay name (the
    /// hivectl profile or named relay it runs for) -> the two values, saved
    /// together. A relay without an entry is started with none, and runs
    /// what its hivectl profile saves or the AI tool's defaults. These are
    /// Claude Code's; another tool's are kept under "relay/tool", so going
    /// back to a tool finds its choice again.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub relay_models: HashMap<String, SavedModel>,

    /// The model and effort for every hive without its own: AI tool -> the two
    /// values. For the hive's own relay, an empty value in `relay_models`
    /// follows these.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub default_models: HashMap<String, SavedModel>,

    /// The limits of a relay's container, for every hive without its own.
    #[serde(default, skip_serializing_if = "RelayLimits::is_empty")]
    pub default_limits: RelayLimits,

    /// The limits a hive has of its own: hive name -> limits. What is not
    /// set here comes from `default_limits`.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub hive_limits: HashMap<String, RelayLimits>,

    /// The limits a named relay has of its own: relay name in lower case ->
    /// limits. What is not set here comes from its hive.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub relay_limits: HashMap<String, RelayLimits>,

    /// How many copies of a relay run at once: relay name in lower case ->
    /// number. A relay without an entry runs once.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub relay_copies: HashMap<String, u32>,

    /// When a check for a newer Forager release last got an answer, as
    /// seconds since the Unix epoch, so a service restarted while the
    /// check keeps failing does not forget how stale the update channel's
    /// last answer is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update_check_last_ok: Option<u64>,

    /// The hive the contributor chose last, by its hivectl profile. A service
    /// started later goes back to it. hivectl's own active profile stays as it
    /// is: Forager does not change it when another hive is chosen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chosen_hive: Option<String>,

    /// The hive whose own relay was started and not stopped by the contributor
    /// since. A service that ends with the relay, at a logout or a crash,
    /// leaves it here, so the next one says that lending was interrupted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lending_for: Option<String>,

    /// The relays that did not stop when the contributor quit Forager anyway.
    /// The next service stops them instead of going on with them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left_running: Vec<String>,

    /// The named relays that run now, each with its AI tool. A service that is
    /// started after this one was lost supervises these again. After a logout
    /// they are the ones that "Start again" starts again.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub named_running: BTreeMap<String, String>,

    /// The skin chosen for every hive, one of [`crate::skin::BUILT_IN`] or
    /// [`crate::skin::NORMAL`]; None for that of the hive Forager works for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skin: Option<String>,

    /// Window geometry/state preferences.
    #[serde(default)]
    pub window: WindowSettings,
}

/// The contributor's agreement to a consent statement.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Consent {
    /// The [`crate::join::CONSENT_STATEMENT_NUMBER`] agreed to.
    pub statement: u32,
    /// When, as seconds since the Unix epoch.
    pub given_at: u64,
}

/// After how many new tasks a relay ends when nobody chose a number, for an AI
/// tool that does not say how much is left.
pub const DEFAULT_TASK_LIMIT: u32 = 3;

/// The highest number of new tasks that can be chosen.
pub const MAX_TASK_LIMIT: u32 = 1000;

/// The longest role name Forager passes on. Hive's own role names are far
/// shorter; the limit only keeps a pasted paragraph out of the environment.
pub const MAX_ROLE_LENGTH: usize = 64;

/// The memory hivectl gives a relay without a limit, in GB.
pub const HIVECTL_MEMORY_GB: u16 = 4;

/// The most copies of one relay hivectl runs.
pub const MAX_COPIES: u32 = 32;

/// The longest name of a copy: the hive cuts a longer one off, and two copies
/// with one name would share a task.
pub const MAX_COPY_NAME_LENGTH: usize = 32;

/// hivectl's name for copy `number` of `relay`. The first copy is the relay.
pub fn copy_name(relay: &str, number: u32) -> String {
    if number <= 1 { relay.to_string() } else { format!("{relay}.{number}") }
}

/// The relay that `name` is a copy of, and the number of the copy. No relay
/// Forager saves has a "." in its name, but a hive can: where the name may be
/// that of a hive itself, look for that first, as [`copy_beside`] does.
pub fn copy_of(name: &str) -> Option<(&str, u32)> {
    let (relay, number) = name.rsplit_once('.')?;
    let number: u32 = number.parse().ok()?;
    let real = (2..=MAX_COPIES).contains(&number) && copy_name(relay, number) == name;
    (real && !relay.is_empty()).then_some((relay, number))
}

/// [`copy_of`] beside the hive's own relay `own`, which is a copy of nothing.
pub fn copy_beside<'a>(name: &'a str, own: Option<&str>) -> Option<(&'a str, u32)> {
    copy_of(name).filter(|_| !own.is_some_and(|own| own.eq_ignore_ascii_case(name)))
}

/// The name of a relay for people: "docs 2" for the copy `docs.2`, as
/// `shownName` in `ui/relay-copies.ts` has it. Commands, addresses, settings and
/// the log keep hivectl's name.
pub fn shown_name(name: &str) -> String {
    copy_of(name).map_or_else(|| name.to_string(), |(relay, number)| format!("{relay} {number}"))
}

/// [`shown_name`] beside the hive's own relay `own`, which keeps its name.
pub fn shown_name_beside(name: &str, own: Option<&str>) -> String {
    copy_beside(name, own).map_or_else(|| name.to_string(), |_| shown_name(name))
}

/// A role as the contributor typed it, in the form the hive compares:
/// trimmed and lower-case. Empty text is `None`, no role. A name with
/// anything but letters, digits, `-` and `_` is refused, with the sentence
/// to show: the value travels to the relay in its environment.
pub fn normalize_role(text: &str) -> std::result::Result<Option<String>, String> {
    let role = text.trim().to_lowercase();
    if role.is_empty() {
        return Ok(None);
    }
    let allowed = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_';
    if role.len() > MAX_ROLE_LENGTH || !role.chars().all(allowed) {
        return Err(format!(
            "A role name is at most {MAX_ROLE_LENGTH} letters, digits, '-' or '_', such as \"reviewer\""
        ));
    }
    Ok(Some(role))
}

/// A model and reasoning effort saved for one relay, or as the default. An
/// empty value is not chosen.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SavedModel {
    /// The model's name, as the AI tool takes it.
    pub model: String,
    /// The reasoning effort, one of [`crate::join::EFFORT_LEVELS`].
    pub effort: String,
}

/// The effort of a hive when neither it nor the defaults have one.
pub const FIRST_EFFORT: &str = "high";

/// A model and effort of which either can be empty, not chosen. Each one that
/// is chosen is checked as in [`checked_model`].
pub fn checked_choice(model: &str, effort: &str) -> std::result::Result<SavedModel, String> {
    let filled = |value: &str, instead: &str| match value {
        "" => instead.to_string(),
        value => value.to_string(),
    };
    checked_model(&filled(model, "none"), &filled(effort, FIRST_EFFORT))?;
    Ok(SavedModel { model: model.to_string(), effort: effort.to_string() })
}

/// A model and effort as the window sends them, in the form that is saved.
/// An empty model with an empty effort is `None`, no choice. Nothing is
/// trimmed or changed: what is saved is what the hive's rules were checked
/// for. A value a relay start would refuse (`check_relay_env_value` in
/// `hive/hivectl.rs`) is refused here, and so is an effort that is not one
/// of [`crate::join::EFFORT_LEVELS`], with the sentence to show, so a saved
/// choice never stops a later start.
pub fn checked_model(model: &str, effort: &str) -> std::result::Result<Option<SavedModel>, String> {
    if model.is_empty() && effort.is_empty() {
        return Ok(None);
    }
    let start_accepts = |field: &str, value: &str| {
        crate::hive::hivectl::check_relay_env_value(field, value).map_err(|e| e.to_string())
    };
    start_accepts("model", model)?;
    start_accepts("effort", effort)?;
    if !crate::join::EFFORT_LEVELS.contains(&effort) {
        return Err(format!(
            "the effort {effort:?} is not one Forager offers ({})",
            crate::join::EFFORT_LEVELS.join(", ")
        ));
    }
    Ok(Some(SavedModel {
        model: model.to_string(),
        effort: effort.to_string(),
    }))
}

/// How much of this computer the container of one relay may use. What is
/// `None` was not chosen: then hivectl uses its own limit, 4 GB of memory and
/// 2 CPUs.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct RelayLimits {
    /// Memory, in GB.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_gb: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpus: Option<u16>,
}

impl RelayLimits {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Whether a relay can be started with these. A limit of 0 would be no
    /// limit to hivectl, which is not what somebody who chose one asked for.
    pub fn is_valid(&self) -> bool {
        self.memory_gb != Some(0) && self.cpus != Some(0)
    }
}

impl Settings {
    pub fn new() -> Self {
        Self {
            quota_reserve_percent: 20,
            ..Default::default()
        }
    }

    /// The AI tool Forager lends. A name in the settings file that Forager
    /// does not know counts as none chosen.
    pub fn tool(&self) -> &str {
        self.tool
            .as_deref()
            .filter(|tool| crate::tools::find(tool).is_some())
            .unwrap_or(crate::join::DEFAULT_TOOL)
    }

    /// The AI tool `hive` has of its own, if Forager still knows it.
    pub fn own_tool(&self, hive: &str) -> Option<&str> {
        let tool = self.hive_tools.get(hive)?;
        crate::tools::find(tool).map(|tool| tool.name)
    }

    /// The AI tool Forager lends to `hive`: its own, or else the default.
    pub fn tool_for(&self, hive: &str) -> &str {
        self.own_tool(hive).unwrap_or_else(|| self.tool())
    }

    /// Choose the AI tool of `hive`, or without one the default. An empty
    /// `tool` gives the hive's own up.
    pub fn set_tool(&mut self, hive: Option<&str>, tool: &str) {
        match hive {
            None => self.tool = (tool != crate::join::DEFAULT_TOOL).then(|| tool.to_string()),
            Some(hive) if tool.is_empty() => {
                self.hive_tools.remove(hive);
            }
            Some(hive) => {
                self.hive_tools.insert(hive.to_string(), tool.to_string());
            }
        }
    }

    /// After how many new tasks a relay of the AI tool `tool` ends, 0 for no
    /// limit. `None` for a tool whose usage hive can read, which has the
    /// reserve.
    pub fn task_limit(&self, tool: &str) -> Option<u32> {
        (!crate::tools::usage_is_readable(tool))
            .then(|| self.task_limits.get(tool).copied().unwrap_or(DEFAULT_TASK_LIMIT))
    }

    /// [`Settings::task_limit`] as a start is given it: `None` for no limit.
    pub fn max_new_tasks(&self, tool: &str) -> Option<u32> {
        self.task_limit(tool).filter(|tasks| *tasks > 0)
    }

    /// The AI tool of the named relay `name`, for which hivectl has saved
    /// `saved` ([`crate::tools::name_of_backend`]). That one holds for a relay
    /// without a record, and for one that has another backend since.
    pub fn relay_tool<'a>(&'a self, name: &str, saved: &'a str) -> &'a str {
        let backend = crate::tools::backend_of(saved);
        self.relay_tools
            .get(&name.to_lowercase())
            .filter(|tool| crate::tools::find(tool).is_some_and(|tool| tool.backend == backend))
            .map_or(saved, String::as_str)
    }

    /// Record the AI tool the relay `name` was added with; `None` for a relay
    /// that is gone.
    pub fn set_relay_tool(&mut self, name: &str, tool: Option<&str>) {
        let name = name.to_lowercase();
        match tool.filter(|tool| crate::tools::shares_backend(tool)) {
            Some(tool) => self.relay_tools.insert(name, tool.to_string()),
            None => self.relay_tools.remove(&name),
        };
    }

    /// Where the model and effort of `relay` are kept for `tool`. A relay's
    /// name has no "/" in it.
    fn model_key(relay: &str, tool: &str) -> String {
        match tool {
            crate::join::DEFAULT_TOOL => relay.to_string(),
            tool => format!("{relay}/{tool}"),
        }
    }

    /// Whether the contributor agreed to the consent statement of this version.
    pub fn has_consent(&self) -> bool {
        self.consent_given_at().is_some()
    }

    /// When the contributor agreed to the consent statement of this version,
    /// in seconds since the Unix epoch, if they did.
    pub fn consent_given_at(&self) -> Option<u64> {
        self.consent
            .as_ref()
            .filter(|given| given.statement == crate::join::CONSENT_STATEMENT_NUMBER)
            .map(|given| given.given_at)
    }

    /// Record that the contributor agreed to the consent statement at
    /// `given_at`, in seconds since the Unix epoch.
    pub fn give_consent(&mut self, given_at: u64) {
        self.consent = Some(Consent {
            statement: crate::join::CONSENT_STATEMENT_NUMBER,
            given_at,
        });
    }

    /// Whether `hive` may be connected to at `address`: it is encrypted, or the
    /// contributor accepted that this one is not.
    pub fn may_connect(&self, hive: &str, address: &str) -> bool {
        match crate::hive::address::HiveAddress::parse(address) {
            Ok(address) if address.is_http() => self.http_accepted.get(hive) == Some(&address.base()),
            Ok(_) => true,
            // Not an address to accept, one with a password in it for example.
            Err(_) => !starts_unencrypted(address),
        }
    }

    /// The agent role the relay saved as `relay` asks its hive for, if any.
    pub fn relay_role(&self, relay: &str) -> Option<&str> {
        self.relay_roles.get(relay).map(String::as_str)
    }

    /// Set the agent role the relay saved as `relay` asks for; `None` goes
    /// back to no role.
    pub fn set_relay_role(&mut self, relay: &str, role: Option<String>) {
        match role {
            Some(role) => self.relay_roles.insert(relay.to_string(), role),
            None => self.relay_roles.remove(relay),
        };
    }

    /// The limits `hive` has of its own.
    pub fn own_limits(&self, hive: &str) -> RelayLimits {
        self.hive_limits.get(hive).copied().unwrap_or_default()
    }

    /// The limits a relay for `hive` is started with: the hive's own, and the
    /// defaults for what it has none for.
    pub fn limits_for(&self, hive: &str) -> RelayLimits {
        let own = self.own_limits(hive);
        RelayLimits {
            memory_gb: own.memory_gb.or(self.default_limits.memory_gb),
            cpus: own.cpus.or(self.default_limits.cpus),
        }
    }

    /// The limits the relay saved as `relay` for `hive` is started with: its
    /// own, and its hive's for what it has none for. The hive's own relay is
    /// saved under the hive's name, and has the hive's limits.
    pub fn limits_for_relay(&self, hive: &str, relay: &str) -> RelayLimits {
        let hive = self.limits_for(hive);
        let own = self.relay_limits.get(&relay.to_lowercase()).copied().unwrap_or_default();
        RelayLimits {
            memory_gb: own.memory_gb.or(hive.memory_gb),
            cpus: own.cpus.or(hive.cpus),
        }
    }

    /// Set the limits the named relay `relay` has of its own.
    pub fn set_relay_limits(&mut self, relay: &str, limits: RelayLimits) {
        let relay = relay.to_lowercase();
        if limits.is_empty() {
            self.relay_limits.remove(&relay);
        } else {
            self.relay_limits.insert(relay, limits);
        }
    }

    /// How many copies of `relay` run at once.
    pub fn copies(&self, relay: &str) -> u32 {
        self.relay_copies.get(&relay.to_lowercase()).copied().unwrap_or(1)
    }

    /// Set how many copies of `relay` run at once.
    pub fn set_copies(&mut self, relay: &str, copies: u32) {
        let relay = relay.to_lowercase();
        if copies <= 1 {
            self.relay_copies.remove(&relay);
        } else {
            self.relay_copies.insert(relay, copies);
        }
    }

    /// Set the limits `hive` has of its own, or the defaults without one.
    pub fn set_limits(&mut self, hive: Option<&str>, limits: RelayLimits) {
        match hive {
            None => self.default_limits = limits,
            Some(hive) if limits.is_empty() => {
                self.hive_limits.remove(hive);
            }
            Some(hive) => {
                self.hive_limits.insert(hive.to_string(), limits);
            }
        }
    }

    /// The default model and effort for the default AI tool.
    pub fn default_model(&self) -> SavedModel {
        self.default_model_for(self.tool())
    }

    /// The default model and effort for `tool`.
    pub fn default_model_for(&self, tool: &str) -> SavedModel {
        self.default_models.get(tool).cloned().unwrap_or_default()
    }

    /// Set the default model and effort for the default AI tool.
    pub fn set_default_model(&mut self, model: SavedModel) {
        let tool = self.tool().to_string();
        if model == SavedModel::default() {
            self.default_models.remove(&tool);
        } else {
            self.default_models.insert(tool, model);
        }
    }

    /// The model and effort the own relay of `hive` is started with: the
    /// hive's own, and the defaults for what it has none for. An agy model
    /// that has its effort in its name runs at that one. `None` when there is
    /// no model.
    pub fn model_for(&self, hive: &str) -> Option<SavedModel> {
        self.model_for_tool(hive, self.tool_for(hive))
    }

    /// [`Self::model_for`] with `tool` as the AI tool. One that chooses its
    /// model itself has none, and one that keeps its own effort has the first.
    pub fn model_for_tool(&self, hive: &str, tool: &str) -> Option<SavedModel> {
        if crate::tools::chooses_model(tool) {
            return None;
        }
        let own = self.relay_model_for(hive, tool).cloned().unwrap_or_default();
        let default = self.default_models.get(tool).cloned().unwrap_or_default();
        let first = |values: [&str; 3]| values.into_iter().find(|v| !v.is_empty()).map(str::to_string);
        let model = first([&own.model, &default.model, ""])?;
        let named = crate::join::effort_in_name(tool, &model).unwrap_or_default();
        let effort = first([named, &own.effort, &default.effort])
            .filter(|_| crate::tools::takes_effort(tool))
            .unwrap_or_else(|| FIRST_EFFORT.to_string());
        Some(SavedModel { model, effort })
    }

    /// The model and effort saved for the relay saved as `relay` and its
    /// AI tool, if any. The hive's own relay is started with
    /// [`Self::model_for`] it.
    pub fn relay_model(&self, relay: &str) -> Option<&SavedModel> {
        self.relay_model_for(relay, self.tool_for(relay))
    }

    /// [`Self::relay_model`] for a relay that runs `tool`.
    pub fn relay_model_for(&self, relay: &str, tool: &str) -> Option<&SavedModel> {
        self.relay_models.get(&Self::model_key(relay, tool))
    }

    /// Forget the model and effort kept here for `relay` under `tool`.
    pub fn forget_relay_model(&mut self, relay: &str, tool: &str) {
        self.relay_models.remove(&Self::model_key(relay, tool));
    }

    /// Save the model and effort the relay saved as `relay` is started
    /// with under its AI tool; `None` goes back to none saved.
    pub fn set_relay_model(&mut self, relay: &str, model: Option<SavedModel>) {
        let key = Self::model_key(relay, self.tool_for(relay));
        match model {
            Some(model) => self.relay_models.insert(key, model),
            None => self.relay_models.remove(&key),
        };
    }
}

/// Cached capabilities for a hive.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CachedCapabilities {
    pub version: String,
    pub supports_paused_state: bool,
    pub supports_model_check: bool,
    pub accepted_models: Vec<String>,
    pub minimum_effort: Option<String>,
}

/// Window-related settings.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct WindowSettings {
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub maximized: bool,
    pub last_screen: Option<String>,
}

/// The configured hivectl path, shared by the window and background service.
/// `None` means `hivectl` on `PATH`; no setting names another path yet.
pub fn hivectl_path() -> Option<String> {
    None
}

/// Path to the settings file.
pub fn settings_path() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("forager")
        .join("settings.json")
}

/// Load settings from disk.
pub fn load_settings() -> crate::error::Result<Settings> {
    let path = settings_path();
    if path.exists() {
        let content = std::fs::read_to_string(&path)?;
        Ok(parse_settings(&content)?)
    } else {
        Ok(Settings::new())
    }
}

/// Read settings from the text of a settings file. A `quota_reserve_percent`
/// above 100, which only a hand edit can write, is read as 100 with a
/// warning, as every other path that sets the reserve holds it.
pub fn parse_settings(text: &str) -> serde_json::Result<Settings> {
    let mut settings: Settings = serde_json::from_str(text)?;
    if settings.quota_reserve_percent > 100 {
        tracing::warn!(
            "quota_reserve_percent {} in the settings file is above 100; using 100",
            settings.quota_reserve_percent
        );
        settings.quota_reserve_percent = 100;
    }
    Ok(settings)
}

/// Save settings to disk.
pub fn save_settings(settings: &Settings) -> crate::error::Result<()> {
    let path = settings_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let content = serde_json::to_string_pretty(settings)?;
    write_atomically(&path, &content)?;
    Ok(())
}

/// `path` with `suffix` added to its file name: `settings.json` and
/// `.tmp` give `settings.json.tmp`.
pub fn with_suffix(path: &std::path::Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// Replace `path` with `contents` in one step: write a temporary file next
/// to it, flush it to disk, then rename it over `path`. A crash or a full
/// disk part of the way leaves the old file whole. The directory is flushed
/// after the rename, so a power loss cannot leave the old file, or none.
pub fn write_atomically(path: &std::path::Path, contents: &str) -> std::io::Result<()> {
    use std::io::Write;
    let temporary = with_suffix(path, ".tmp");
    let result = (|| {
        let mut file = std::fs::File::create(&temporary)?;
        file.write_all(contents.as_bytes())?;
        file.sync_all()?;
        std::fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
        return result;
    }
    sync_parent_directory(path)
}

/// Flush the directory that holds `path`, so a rename into it survives a
/// power loss. A path with no parent names the current directory.
pub fn sync_parent_directory(path: &std::path::Path) -> std::io::Result<()> {
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => std::path::Path::new("."),
    };
    std::fs::File::open(parent)?.sync_all()
}

/// Whether an address that cannot be read still says it is without encryption.
fn starts_unencrypted(address: &str) -> bool {
    let address = address.trim().to_ascii_lowercase();
    address.starts_with("http:") || address.starts_with("ws:")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reserve_above_100_in_the_file_is_read_as_100() {
        let text = r#"{"start_at_login": false, "quota_reserve_percent": 150}"#;
        assert_eq!(parse_settings(text).unwrap().quota_reserve_percent, 100);
        let text = r#"{"start_at_login": false, "quota_reserve_percent": 100}"#;
        assert_eq!(parse_settings(text).unwrap().quota_reserve_percent, 100);
        let text = r#"{"start_at_login": false, "quota_reserve_percent": 35}"#;
        assert_eq!(parse_settings(text).unwrap().quota_reserve_percent, 35);
    }

    #[test]
    fn a_reserve_above_255_in_the_file_does_not_load() {
        let text = r#"{"start_at_login": false, "quota_reserve_percent": 300}"#;
        assert!(parse_settings(text).is_err());
    }

    #[test]
    fn an_atomic_write_replaces_the_file_and_leaves_no_temporary() {
        let dir = std::env::temp_dir().join(format!("forager-atomic-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.json");
        write_atomically(&file, "old").unwrap();
        write_atomically(&file, "new").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "new");
        assert!(!with_suffix(&file, ".tmp").exists());
        sync_parent_directory(&file).unwrap();
        assert!(sync_parent_directory(&dir.join("missing/x")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failed_atomic_write_leaves_the_old_file_whole() {
        let dir = std::env::temp_dir().join(format!("forager-atomic-fail-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.json");
        write_atomically(&file, "old").unwrap();
        // A directory in the way makes the rename fail.
        let blocked = dir.join("blocked");
        std::fs::create_dir_all(blocked.join("inner")).unwrap();
        assert!(write_atomically(&blocked, "new").is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "old");
        assert!(!with_suffix(&blocked, ".tmp").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_unencrypted_address_that_cannot_be_accepted_is_never_used() {
        let mut s = Settings::new();
        for address in ["http://bee:secret-placeholder@hive.example", " WS://hive.example/a,b"] {
            s.http_accepted.insert("bees".into(), address.into());
            assert!(!s.may_connect("bees", address), "{address}");
        }
        assert!(s.may_connect("bees", "wss://hive.example/contribute"));
        assert!(s.may_connect("bees", ""));
    }

    #[test]
    fn settings_defaults() {
        let s = Settings::new();
        assert_eq!(s.quota_reserve_percent, 20);
        assert!(!s.start_at_login);
    }

    #[test]
    fn consent_roundtrip() {
        let mut s = Settings::new();
        assert!(!s.has_consent());
        s.give_consent(1_798_000_000);
        let text = serde_json::to_string(&s).unwrap();
        let read: Settings = serde_json::from_str(&text).unwrap();
        assert!(read.has_consent());
        assert_eq!(read.consent, s.consent);
    }

    #[test]
    fn each_relay_keeps_its_own_role() {
        let mut s = Settings::new();
        assert_eq!(s.relay_role("bees"), None);
        s.set_relay_role("bees", Some("scanner".into()));
        s.set_relay_role("bees-review", Some("reviewer".into()));
        assert_eq!(s.relay_role("bees"), Some("scanner"));
        assert_eq!(s.relay_role("bees-review"), Some("reviewer"));
        s.set_relay_role("bees", None);
        assert_eq!(s.relay_role("bees"), None);
        assert_eq!(s.relay_role("bees-review"), Some("reviewer"));
    }

    /// Settings written before roles existed load with no role, and
    /// settings without a role are written as they were before.
    #[test]
    fn settings_without_roles_read_and_write_as_before() {
        let old = r#"{"start_at_login":false,"quota_reserve_percent":20}"#;
        let s: Settings = serde_json::from_str(old).unwrap();
        assert!(s.relay_roles.is_empty());
        assert!(!serde_json::to_string(&s).unwrap().contains("relay_roles"));
    }

    /// Settings written before the update-check timestamp existed load
    /// with none, and settings without one are written as they were
    /// before.
    #[test]
    fn settings_without_the_update_check_timestamp_read_and_write_as_before() {
        let old = r#"{"start_at_login":false,"quota_reserve_percent":20}"#;
        let s: Settings = serde_json::from_str(old).unwrap();
        assert_eq!(s.update_check_last_ok, None);
        assert!(!serde_json::to_string(&s).unwrap().contains("update_check_last_ok"));
    }

    #[test]
    fn a_typed_role_is_trimmed_and_lower_cased() {
        assert_eq!(normalize_role("  Reviewer "), Ok(Some("reviewer".into())));
        assert_eq!(normalize_role("ci-maintainer"), Ok(Some("ci-maintainer".into())));
        assert_eq!(normalize_role(""), Ok(None));
        assert_eq!(normalize_role("   "), Ok(None));
        assert!(normalize_role("reviewer; rm -rf").is_err());
        assert!(normalize_role("a=b").is_err());
        assert!(normalize_role(&"r".repeat(MAX_ROLE_LENGTH + 1)).is_err());
    }

    fn saved(model: &str, effort: &str) -> SavedModel {
        SavedModel {
            model: model.into(),
            effort: effort.into(),
        }
    }

    /// The model and effort are kept per relay, the two together, and are
    /// written to the settings file under `relay_models`.
    #[test]
    fn each_relay_keeps_its_own_saved_model_and_effort() {
        let mut s = Settings::new();
        assert_eq!(s.relay_model("bees"), None);
        s.set_relay_model("bees", Some(saved("claude-opus-5-5", "high")));
        s.set_relay_model("bees-review", Some(saved("claude-sonnet-5-5", "medium")));
        assert_eq!(s.relay_model("bees"), Some(&saved("claude-opus-5-5", "high")));
        assert_eq!(s.relay_model("bees-review"), Some(&saved("claude-sonnet-5-5", "medium")));
        s.set_relay_model("bees", None);
        assert_eq!(s.relay_model("bees"), None);
        assert_eq!(s.relay_model("bees-review"), Some(&saved("claude-sonnet-5-5", "medium")));

        let written = serde_json::to_string(&s).unwrap();
        assert!(
            written.contains(
                r#""relay_models":{"bees-review":{"model":"claude-sonnet-5-5","effort":"medium"}}"#
            ),
            "{written}"
        );
        let read: Settings = serde_json::from_str(&written).unwrap();
        assert_eq!(read.relay_model("bees-review"), Some(&saved("claude-sonnet-5-5", "medium")));
    }

    /// Settings written before a model and effort could be saved load with
    /// none, and settings without one are written as they were before.
    #[test]
    fn settings_without_a_saved_model_read_and_write_as_before() {
        let old = r#"{"start_at_login":false,"quota_reserve_percent":20,"relay_roles":{"bees":"reviewer"}}"#;
        let s: Settings = serde_json::from_str(old).unwrap();
        assert!(s.relay_models.is_empty());
        assert_eq!(s.relay_model("bees"), None);
        assert_eq!(s.relay_role("bees"), Some("reviewer"));
        assert!(!serde_json::to_string(&s).unwrap().contains("relay_models"));
    }

    /// What a relay start would refuse is refused before it is saved, with
    /// a sentence that names the field, and so is an effort Forager does
    /// not offer. An empty model with an empty effort is no choice.
    #[test]
    fn a_saved_model_and_effort_are_checked_first() {
        assert_eq!(
            checked_model("claude-opus-5-5", "high"),
            Ok(Some(saved("claude-opus-5-5", "high")))
        );
        for effort in crate::join::EFFORT_LEVELS {
            assert_eq!(checked_model("m", effort), Ok(Some(saved("m", effort))));
        }
        assert_eq!(checked_model("", ""), Ok(None));

        let space = "the model for this relay start contains ' ', which a relay's environment cannot carry";
        let offered = "is not one Forager offers (low, medium, high, xhigh, max)";
        let refused = [
            ("claude opus", "high", space.to_string()),
            (" claude-opus-5-5", "high", space.to_string()),
            ("", "high", "the model for this relay start is empty".to_string()),
            ("claude-opus-5-5", "", "the effort for this relay start is empty".to_string()),
            (
                "claude-opus-5-5",
                "$(id)",
                "the effort for this relay start contains '$', which a relay's environment cannot carry"
                    .to_string(),
            ),
            ("claude-opus-5-5", "extreme", format!("the effort \"extreme\" {offered}")),
            ("claude-opus-5-5", "HIGH", format!("the effort \"HIGH\" {offered}")),
        ];
        for (model, effort, why) in refused {
            assert_eq!(checked_model(model, effort), Err(why), "{model:?} {effort:?}");
        }
    }
}
