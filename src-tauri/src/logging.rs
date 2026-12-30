//! The tracing sink the window process and the `--service` background
//! process write to. The sink itself is `forager-core`'s, which the browser
//! version's processes write too, so their events land side by side; what
//! is the window's own is the filter, which quiets Tauri's own logs.

pub use forager_core::logging::log_dir;
use tracing_subscriber::EnvFilter;

/// Install the process-wide tracing subscriber. Called first thing in
/// `main`, before the `--service` branch, so every later event — window
/// or service — has somewhere to go.
pub fn init() {
    forager_core::logging::init(EnvFilter::new("forager=info,tauri=warn"));
}
