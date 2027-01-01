//! `forager-web --version` prints the version and ends, without starting
//! Forager (#947).

use std::process::Command;
use std::time::{Duration, Instant};

#[test]
fn version_prints_the_version_and_starts_nothing() {
    let home = tempfile::tempdir().unwrap();
    let started = Instant::now();
    let out = Command::new(env!("CARGO_BIN_EXE_forager-web"))
        .arg("--version")
        // Somewhere empty: a service started by mistake would leave its socket
        // and its log here.
        .env("HOME", home.path())
        .env("XDG_RUNTIME_DIR", home.path())
        .env("XDG_STATE_HOME", home.path().join("state"))
        .env("XDG_CONFIG_HOME", home.path().join("config"))
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .output()
        .unwrap();
    assert!(out.status.success(), "exit status {:?}", out.status);
    let printed = String::from_utf8(out.stdout).unwrap();
    assert_eq!(printed, format!("Forager {}\n", env!("CARGO_PKG_VERSION")));
    // A start would wait for the service, and print where to open it.
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(String::from_utf8(out.stderr).unwrap().is_empty());
    assert_eq!(
        std::fs::read_dir(home.path()).unwrap().count(),
        0,
        "it left files"
    );
}
