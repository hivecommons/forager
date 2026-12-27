//! The API keys of AI tools that have no sign-in of their own. A stub: it
//! keeps nothing yet.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// A value that must not be shown. Its `Debug` output hides it, and it has no
/// `Display`. It is serialized only for the window's request to the service.
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(transparent)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// The value itself, for the one place that needs it.
    pub fn reveal(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("[hidden]")
    }
}

/// Why a key could not be saved, removed or read. No message has the key.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum KeyError {
    #[error(
        "Forager could not use this desktop's password store, so API keys cannot be kept: {0}"
    )]
    Store(String),
    #[error("{0}")]
    Refused(String),
    #[error(
        "The API key saved for {tool} ({name}) is no longer in the desktop's password store. Enter it again in Preferences"
    )]
    Missing { tool: String, name: String },
}

/// A desktop's password store, or a test's stand-in for it.
pub trait SecretStore: Send + Sync {
    fn get(&self, tool: &str, name: &str) -> Result<Option<Secret>, KeyError>;
    fn set(&self, tool: &str, name: &str, value: &Secret) -> Result<(), KeyError>;
    /// Remove a value. One that is not there is no error.
    fn remove(&self, tool: &str, name: &str) -> Result<(), KeyError>;
}

/// The names a key is saved for, by AI tool. Never the keys.
pub type KeyNames = BTreeMap<String, BTreeSet<String>>;

pub struct ToolKeys;

impl ToolKeys {
    pub fn new(_store: Arc<dyn SecretStore>, _names_file: PathBuf) -> Self {
        Self
    }

    pub fn names(&self) -> KeyNames {
        KeyNames::new()
    }

    pub fn save(&self, _tool: &str, _name: &str, _key: &Secret) -> Result<(), KeyError> {
        Ok(())
    }

    pub fn remove(&self, _tool: &str, _name: &str) -> Result<(), KeyError> {
        Ok(())
    }
}

pub struct SecretTool;

impl SecretTool {
    pub fn with_program(_program: impl Into<PathBuf>, _timeout: Duration) -> Self {
        Self
    }
}

impl SecretStore for SecretTool {
    fn get(&self, _tool: &str, _name: &str) -> Result<Option<Secret>, KeyError> {
        Ok(None)
    }

    fn set(&self, _tool: &str, _name: &str, _value: &Secret) -> Result<(), KeyError> {
        Ok(())
    }

    fn remove(&self, _tool: &str, _name: &str) -> Result<(), KeyError> {
        Ok(())
    }
}

/// A password store in memory, for tests.
#[cfg(any(test, feature = "test-support"))]
#[derive(Default)]
pub struct FakeSecretStore {
    keys: Mutex<BTreeMap<(String, String), String>>,
    broken: std::sync::atomic::AtomicBool,
}

#[cfg(any(test, feature = "test-support"))]
impl FakeSecretStore {
    /// Make every call fail, as on a desktop without a password store.
    pub fn set_broken(&self, broken: bool) {
        self.broken.store(broken, std::sync::atomic::Ordering::Relaxed);
    }

    /// Lose every key, as when the contributor resets the store.
    pub fn wipe(&self) {
        self.keys.lock().unwrap().clear();
    }

    fn keys(&self) -> Result<std::sync::MutexGuard<'_, BTreeMap<(String, String), String>>, KeyError> {
        if self.broken.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(KeyError::Store("no store on this desktop".into()));
        }
        Ok(self.keys.lock().unwrap())
    }
}

#[cfg(any(test, feature = "test-support"))]
impl SecretStore for FakeSecretStore {
    fn get(&self, tool: &str, name: &str) -> Result<Option<Secret>, KeyError> {
        Ok(self.keys()?.get(&(tool.into(), name.into())).map(Secret::new))
    }

    fn set(&self, tool: &str, name: &str, value: &Secret) -> Result<(), KeyError> {
        self.keys()?.insert((tool.into(), name.into()), value.0.clone());
        Ok(())
    }

    fn remove(&self, tool: &str, name: &str) -> Result<(), KeyError> {
        self.keys()?.remove(&(tool.into(), name.into()));
        Ok(())
    }
}
