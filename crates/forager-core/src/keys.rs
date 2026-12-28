//! The API keys of AI tools that have no sign-in of their own. A key is kept
//! in the desktop's password store. Forager's settings, its state and its logs
//! only ever have the name of the variable it is for.
//!
//! The store is reached with libsecret's `secret-tool`, which the Flatpak's
//! runtime carries. Inside the Flatpak libsecret keeps the keys in the app's
//! own folder, encrypted with a key it asks the desktop's Secret portal for,
//! so Forager needs no permission for it and cannot see other programs'
//! passwords. Outside the Flatpak it uses the desktop's Secret Service.

use crate::hive::openrouter::{self, KeyCredit};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The variables a key can be saved for: the ones hivectl hands to a relay's
/// container by name (hive's `relayProviderEnvNames`, and for the backend
/// `litellm` `ANTHROPIC_AUTH_TOKEN`) that hold a key. Any
/// other name is refused, since the variable goes to a program on the host.
pub const KEY_NAMES: [&str; 15] = [
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "BOBSHELL_API_KEY",
    "BOB_API_KEY",
    "GEMINI_API_KEY",
    "GOOGLE_API_KEY",
    "GOOSE_API_KEY",
    "HIVE_LITELLM_API_KEY",
    "KILO_API_KEY",
    "LLM_API_KEY",
    "META_API_KEY",
    "OLLAMA_API_KEY",
    "OMNIGENT_API_KEY",
    "OPENAI_API_KEY",
    "OPENROUTER_API_KEY",
];

/// The longest key Forager takes. The variables of one start are written to a
/// pipe before anything reads it, and a pipe holds 64 KiB.
const MAX_KEY_LENGTH: usize = 4096;

/// How long the password store may take. It can be asking the contributor to
/// unlock it.
const STORE_TIMEOUT: Duration = Duration::from_secs(60);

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

/// The keys saved for AI tools: the password store that has them, and a file
/// that says which there are, so that showing it unlocks nothing.
pub struct ToolKeys {
    store: Arc<dyn SecretStore>,
    names_file: PathBuf,
    changing: Mutex<()>,
    openrouter_credit: Mutex<CreditRead>,
}

/// What OpenRouter last said about the saved key.
#[derive(Default)]
struct CreditRead {
    /// How often the key was changed, so that an answer about an earlier one is
    /// not kept.
    changes: u64,
    credit: Option<KeyCredit>,
}

/// The addresses of the contributor's own servers, by AI tool.
pub type Addresses = BTreeMap<String, String>;

impl ToolKeys {
    pub fn new(store: Arc<dyn SecretStore>, names_file: PathBuf) -> Self {
        Self {
            store,
            names_file,
            changing: Mutex::new(()),
            openrouter_credit: Mutex::default(),
        }
    }

    /// What OpenRouter last said is left on the saved key.
    pub fn openrouter_credit(&self) -> Option<KeyCredit> {
        self.credit_read().credit
    }

    /// Ask `read` about the saved OpenRouter key, and keep the answer unless
    /// the key was changed meanwhile.
    pub fn read_openrouter_credit(
        &self,
        read: impl FnOnce() -> Option<KeyCredit>,
    ) -> Option<KeyCredit> {
        let changes = self.credit_read().changes;
        let credit = read();
        let mut kept = self.credit_read();
        if kept.changes == changes {
            kept.credit = credit;
        }
        credit
    }

    fn credit_read(&self) -> std::sync::MutexGuard<'_, CreditRead> {
        self.openrouter_credit.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn forget_credit(&self, tool: &str) {
        if tool == openrouter::TOOL {
            let mut kept = self.credit_read();
            kept.changes += 1;
            kept.credit = None;
        }
    }

    /// The desktop's password store, with the names beside Forager's settings.
    pub fn production() -> Self {
        Self::new(
            Arc::new(SecretTool::default()),
            crate::settings::settings_path().with_file_name("tool-keys.json"),
        )
    }

    /// Which keys are saved. Does not ask the password store.
    pub fn names(&self) -> KeyNames {
        match std::fs::read_to_string(&self.names_file) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|e| {
                tracing::warn!("cannot read which API keys are saved: {e}");
                KeyNames::new()
            }),
            Err(_) => KeyNames::new(),
        }
    }

    /// Save `key` for `tool`, as the variable `name`, in place of one saved
    /// before.
    pub fn save(&self, tool: &str, name: &str, key: &Secret) -> Result<(), KeyError> {
        self.save_for(tool, name, key, None)
    }

    /// [`Self::save`] a key that was entered for the server at `address`, empty
    /// for none. Refused when the address of another one is saved by now, as
    /// after a change that waited for the password store.
    pub fn save_for(
        &self,
        tool: &str,
        name: &str,
        key: &Secret,
        address: Option<&str>,
    ) -> Result<(), KeyError> {
        check_owner(tool, name)?;
        let key = checked_key(key)?;
        let _one_at_a_time = self.changing.lock().unwrap_or_else(|e| e.into_inner());
        let saved = self.addresses().remove(tool).unwrap_or_default();
        if address.is_some_and(|address| address != saved && !same_server(&saved, address)) {
            return Err(KeyError::Refused(
                "The address changed before the key was saved. Enter the key for the new server."
                    .into(),
            ));
        }
        self.store.set(tool, name, &key)?;
        self.forget_credit(tool);
        let mut names = self.names();
        names.entry(tool.into()).or_default().insert(name.into());
        self.write(&names)
    }

    /// Forget the key saved for `tool` as `name`, if there is one.
    pub fn remove(&self, tool: &str, name: &str) -> Result<(), KeyError> {
        check_owner(tool, name)?;
        let _one_at_a_time = self.changing.lock().unwrap_or_else(|e| e.into_inner());
        self.store.remove(tool, name)?;
        self.forget_credit(tool);
        let mut names = self.names();
        if let Some(saved) = names.get_mut(tool) {
            saved.remove(name);
        }
        names.retain(|_, saved| !saved.is_empty());
        self.write(&names)
    }

    /// What a start of `tool` is given: the keys saved for it, and the address
    /// of its server. A change of either waits until both are read, also while
    /// the desktop asks for the password store to be unlocked, so that no
    /// server is given the key of another one.
    #[allow(clippy::type_complexity)]
    pub fn for_start(
        &self,
        tool: &str,
    ) -> Result<(Vec<(String, Secret)>, Option<String>), KeyError> {
        let _one_at_a_time = self.changing.lock().unwrap_or_else(|e| e.into_inner());
        Ok((self.load(tool)?, self.addresses().remove(tool)))
    }

    /// Every key saved for `tool`, with the variable each is for. Fails when
    /// one that was saved is gone, or the one the tool cannot work without, so
    /// that a relay never starts without it: hivectl would then hand on the one
    /// of the service's own environment, which is for another server.
    pub fn load(&self, tool: &str) -> Result<Vec<(String, Secret)>, KeyError> {
        let mut names = self.names().remove(tool).unwrap_or_default();
        names.extend(crate::tools::required_key(tool).map(String::from));
        names
            .into_iter()
            .map(|name| {
                // The file could have been changed by hand.
                check_owner(tool, &name)?;
                match self.store.get(tool, &name)? {
                    Some(key) => Ok((name.clone(), checked_key(&key)?)),
                    None => Err(KeyError::Missing {
                        tool: tool.into(),
                        name,
                    }),
                }
            })
            .collect()
    }

    fn write(&self, names: &KeyNames) -> Result<(), KeyError> {
        write_json(&self.names_file, names)
            .map_err(|e| KeyError::Store(format!("{}: {e}", self.names_file.display())))
    }

    /// Addresses are no secret: they are in a file of their own, beside the
    /// names.
    fn addresses_file(&self) -> PathBuf {
        self.names_file.with_file_name("tool-addresses.json")
    }

    /// The addresses saved for AI tools.
    pub fn addresses(&self) -> Addresses {
        let Ok(text) = std::fs::read_to_string(self.addresses_file()) else {
            return Addresses::new();
        };
        serde_json::from_str(&text).unwrap_or_else(|e| {
            tracing::warn!("cannot read the addresses saved for AI tools: {e}");
            Addresses::new()
        })
    }

    /// Save the address of the server `tool` uses; an empty one forgets it. A
    /// key saved for one server is for no other: when the address was that of
    /// another server, or is emptied, the key is removed first. If that fails,
    /// the address stays too.
    pub fn save_address(&self, tool: &str, address: &str) -> Result<(), KeyError> {
        if !crate::tools::asks_address(tool) {
            return Err(KeyError::Refused(format!("{tool} has no address to choose")));
        }
        let address = checked_address(address)?;
        let _one_at_a_time = self.changing.lock().unwrap_or_else(|e| e.into_inner());
        let mut addresses = self.addresses();
        let stays = |old: &String| address.as_ref().is_some_and(|new| same_server(old, new));
        if addresses.get(tool).is_some_and(|old| !stays(old)) {
            let mut names = self.names();
            // The store is asked only when it has a key for this tool.
            if let Some(saved) = names.remove(tool) {
                for name in saved {
                    self.store.remove(tool, &name)?;
                }
                self.write(&names)?;
            }
        }
        match address {
            Some(address) => addresses.insert(tool.into(), address),
            None => addresses.remove(tool),
        };
        write_json(&self.addresses_file(), &addresses)
            .map_err(|e| KeyError::Refused(format!("{}: {e}", self.addresses_file().display())))
    }
}

/// Whether two addresses are of one server: only what follows the host and the
/// port may differ.
fn same_server(one: &str, other: &str) -> bool {
    match (reqwest::Url::parse(one), reqwest::Url::parse(other)) {
        (Ok(one), Ok(other)) => one.origin() == other.origin(),
        _ => false,
    }
}

fn write_json(file: &std::path::Path, value: &impl Serialize) -> std::io::Result<()> {
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent)?;
    }
    crate::settings::write_atomically(file, &serde_json::to_string_pretty(value)?)
}

/// An address as it was typed, in the form Claude Code takes: it adds
/// `/v1/messages` itself. `None` for an empty one. A user name or password in
/// it is refused: an address is shown, saved and logged as it is.
pub fn checked_address(address: &str) -> Result<Option<String>, KeyError> {
    let address = address.trim();
    if address.is_empty() {
        return Ok(None);
    }
    let refused = |text: &str| Err(KeyError::Refused(text.into()));
    let Ok(url) = reqwest::Url::parse(address) else {
        return refused("Enter the whole address, such as https://litellm.example.com");
    };
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return refused("The address has to start with https:// or http://");
    }
    if !url.username().is_empty() || url.password().is_some() {
        return refused("Leave the user name and password out of the address");
    }
    if url.query().is_some() || url.fragment().is_some() {
        return refused("Leave out what follows ? or # in the address");
    }
    let host = url.host_str().unwrap_or_default().trim_matches(['[', ']']);
    let this_computer = match host.parse::<std::net::IpAddr>() {
        Ok(ip) => ip.is_loopback() || ip.is_unspecified(),
        Err(_) => host == "localhost" || host.ends_with(".localhost"),
    };
    if this_computer {
        return refused(
            "A task runs in a container, where that address is the container itself. Use this computer's name or address on your network",
        );
    }
    let address = url.as_str().trim_end_matches('/');
    let address = address.strip_suffix("/v1").unwrap_or(address).trim_end_matches('/');
    if crate::hive::hivectl::check_relay_env_value("address", address).is_err() {
        return refused("That address has a character a relay cannot be given");
    }
    Ok(Some(address.to_string()))
}

/// Refuse a tool or a variable a key cannot be for.
fn check_owner(tool: &str, name: &str) -> Result<(), KeyError> {
    let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
    if tool.is_empty() || tool.len() > 64 || !tool.chars().all(plain) {
        return Err(KeyError::Refused("That is not the name of an AI tool".into()));
    }
    if !KEY_NAMES.contains(&name) {
        return Err(KeyError::Refused(
            "Forager does not keep an API key under that name".into(),
        ));
    }
    Ok(())
}

/// `key` without the white space a paste brings along. Refused when nothing is
/// left, or when it has a character no API key has.
fn checked_key(key: &Secret) -> Result<Secret, KeyError> {
    let key = key.reveal().trim();
    if key.is_empty() {
        return Err(KeyError::Refused("Enter an API key".into()));
    }
    if key.len() > MAX_KEY_LENGTH || !key.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(KeyError::Refused(format!(
            "That does not look like an API key: it is at most {MAX_KEY_LENGTH} characters, without spaces"
        )));
    }
    Ok(Secret::new(key))
}

/// `text` with every one of `secrets` replaced, for output of a program that
/// was given them. A very short one, such as a placeholder for a server that
/// checks none, is left: it would match ordinary words.
pub(crate) fn hide(mut text: String, secrets: &[(String, Secret)]) -> String {
    for (_, secret) in secrets {
        if secret.reveal().len() >= 8 {
            text = text.replace(secret.reveal(), "[hidden]");
        }
    }
    text
}

/// A key as the window sends it, with the address of the server it was entered
/// for, empty for none. A window from before this was asked says no address.
#[derive(Debug, Clone)]
pub struct EnteredKey {
    pub key: Secret,
    pub address: Option<String>,
}

/// The desktop's password store, through libsecret's `secret-tool`. A key goes
/// to it on stdin and comes back on stdout, never on a command line.
pub struct SecretTool {
    program: PathBuf,
    timeout: Duration,
}

impl Default for SecretTool {
    fn default() -> Self {
        Self::with_program("secret-tool", STORE_TIMEOUT)
    }
}

impl SecretTool {
    pub fn with_program(program: impl Into<PathBuf>, timeout: Duration) -> Self {
        Self {
            program: program.into(),
            timeout,
        }
    }

    /// Run `secret-tool` for one key. Gives its exit code, what it printed and
    /// its message.
    fn run(
        &self,
        action: &[&str],
        (tool, name): (&str, &str),
        input: Option<&Secret>,
    ) -> Result<(i32, String, String), KeyError> {
        let failed = |e: std::io::Error| KeyError::Store(match e.kind() {
            std::io::ErrorKind::NotFound => {
                "secret-tool is not installed. Your system's package for it is called libsecret, libsecret-tools or similar".into()
            }
            _ => format!("secret-tool: {e}"),
        });
        // Quick: the output is a key or a line of text, so it fits the pipes.
        let mut child = Command::new(&self.program)
            .args(action)
            .args(["app", "io.github.hivecommons.Forager", "tool", tool, "name", name])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(failed)?;
        if let Some(mut stdin) = child.stdin.take() {
            // One that ended without reading is judged by its exit code.
            let _ = stdin.write_all(input.map_or("", Secret::reveal).as_bytes());
        }
        let deadline = Instant::now() + self.timeout;
        let status = loop {
            match child.try_wait().map_err(failed)? {
                Some(status) => break status,
                None if Instant::now() >= deadline => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(KeyError::Store("it did not answer. Unlock it and try again".into()));
                }
                None => std::thread::sleep(Duration::from_millis(20)),
            }
        };
        let mut text = [String::new(), String::new()];
        if let Some(mut out) = child.stdout.take() {
            out.read_to_string(&mut text[0]).map_err(failed)?;
        }
        if let Some(mut err) = child.stderr.take() {
            err.read_to_string(&mut text[1]).map_err(failed)?;
        }
        let [out, err] = text;
        Ok((status.code().unwrap_or(-1), out, err.trim().to_string()))
    }
}

impl SecretStore for SecretTool {
    fn get(&self, tool: &str, name: &str) -> Result<Option<Secret>, KeyError> {
        match self.run(&["lookup"], (tool, name), None)? {
            (0, key, _) => Ok(Some(Secret(key))),
            // It ends with 1 for a key that is not there too, and says nothing.
            (1, _, message) if message.is_empty() => Ok(None),
            (code, _, message) => Err(store_error(code, message)),
        }
    }

    fn set(&self, tool: &str, name: &str, value: &Secret) -> Result<(), KeyError> {
        let label = format!("--label=Forager: {name} for {tool}");
        match self.run(&["store", &label], (tool, name), Some(value))? {
            (0, _, _) => Ok(()),
            (code, _, message) => Err(store_error(code, message)),
        }
    }

    fn remove(&self, tool: &str, name: &str) -> Result<(), KeyError> {
        match self.run(&["clear"], (tool, name), None)? {
            (0, _, _) => Ok(()),
            (1, _, message) if message.is_empty() => Ok(()),
            (code, _, message) => Err(store_error(code, message)),
        }
    }
}

fn store_error(code: i32, message: String) -> KeyError {
    KeyError::Store(if message.is_empty() {
        format!("secret-tool ended with {code}")
    } else {
        message
    })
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
