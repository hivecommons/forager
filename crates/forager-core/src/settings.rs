//! Forager's own settings (not shared with hivectl).

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

/// Persistent settings for Forager.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Settings {
    /// Whether to start the service at user login.
    pub start_at_login: bool,

    /// Percentage of AI quota to reserve for the user (0-100).
    pub quota_reserve_percent: u8,

    /// Consent records: "hive/tool" -> given.
    #[serde(default)]
    pub consent_records: HashMap<String, bool>,

    /// Last known hive capabilities (for offline display).
    #[serde(default)]
    pub cached_capabilities: HashMap<String, CachedCapabilities>,

    /// Window geometry/state preferences.
    #[serde(default)]
    pub window: WindowSettings,
}

impl Settings {
    pub fn new() -> Self {
        Self {
            quota_reserve_percent: 20,
            ..Default::default()
        }
    }

    /// Check if consent was given for a hive and tool.
    pub fn has_consent(&self, hive: &str, tool: &str) -> bool {
        self.consent_records.get(&format!("{}/{}", hive, tool)).copied().unwrap_or(false)
    }

    /// Record consent for a hive and tool.
    pub fn set_consent(&mut self, hive: &str, tool: &str, given: bool) {
        self.consent_records.insert(format!("{}/{}", hive, tool), given);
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
        Ok(serde_json::from_str(&content)?)
    } else {
        Ok(Settings::new())
    }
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
/// disk part of the way leaves the old file whole.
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
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_defaults() {
        let s = Settings::new();
        assert_eq!(s.quota_reserve_percent, 20);
        assert!(!s.start_at_login);
    }

    #[test]
    fn consent_roundtrip() {
        let mut s = Settings::new();
        assert!(!s.has_consent("my-hive", "claude-code"));
        s.set_consent("my-hive", "claude-code", true);
        assert!(s.has_consent("my-hive", "claude-code"));
        assert!(!s.has_consent("other-hive", "claude-code"));
        s.set_consent("my-hive", "claude-code", false);
        assert!(!s.has_consent("my-hive", "claude-code"));
    }
}
