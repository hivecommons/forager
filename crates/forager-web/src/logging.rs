//! The tracing sink the server process and the `--service` background
//! process write to. The sink itself is `forager-core`'s, so the
//! `forager-core` code that runs in either process writes there too and
//! their events land side by side; what is this crate's own is the
//! filter, which follows `RUST_LOG`.

pub use forager_core::logging::log_dir;
use tracing_subscriber::EnvFilter;

/// Install the process-wide tracing subscriber. Called first thing in
/// `main`, before the `--service` branch, so every later event — server
/// or service — has somewhere to go.
pub fn init() {
    forager_core::logging::init(
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
    );
}
