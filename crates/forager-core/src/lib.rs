//! Platform-independent types and logic for Forager.

pub mod computer;
pub mod error;
pub mod feedback;
pub mod logging;
pub mod protocol;
pub mod reason;
pub mod settings;
pub mod setup;
pub mod skin;
pub mod state;
pub mod status;
pub mod hive;
pub mod host;
pub mod keys;
pub mod signin;
pub mod join;
pub mod service;
pub mod session;
pub mod tools;
pub mod version;

pub use error::{Error, Result};
pub use protocol::{Command, Event, PROTOCOL_VERSION, MIN_PROTOCOL_VERSION, CommandExt, EventExt, versions_compatible, version_mismatch_event};
pub use reason::{Reason, LoginType};
pub use settings::{Settings, load_settings, save_settings, settings_path, CachedCapabilities, WindowSettings};
pub use state::{ForagerState, Mode, HiveRef, RelayView, RelayStatus, TaskView, QuotaView, SetupChecks, CheckResult, Capabilities, Capability, CapabilityCheck};

#[cfg(test)]
mod tests {
    // Integration tests live in the tests/ directory
}

#[cfg(test)]
#[path = "../tests/captured_log/mod.rs"]
mod captured_log;
