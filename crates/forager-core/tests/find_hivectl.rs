//! Finding a hivectl that is in `~/.local/bin` while the session's `PATH` does
//! not have that folder. The test changes the environment of its process, so
//! it is the only one in this file.

use forager_core::hive::hivectl::auth::AuthCapabilities;
use forager_core::hive::hivectl::HivectlClient;
use forager_core::hive::{Hive, HiveError};
use std::os::unix::fs::PermissionsExt;

const HIVECTL: &str = r#"#!/bin/sh
case "$1" in
  capabilities) echo '{"features":["relay.start"]}' ;;
  hives) echo '[{"name":"bees","hub":"wss://bees.example/contribute","active":true}]' ;;
esac
"#;

/// The client is made while there is no hivectl, as the background service
/// makes its own, and finds the one that is installed later.
#[tokio::test]
async fn a_hivectl_installed_later_is_found_without_a_restart() {
    let home = tempfile::tempdir().unwrap();
    // SAFETY: this is the only test of the process, and nothing it started
    // reads the environment yet.
    unsafe {
        std::env::set_var("HOME", home.path());
        std::env::set_var("PATH", "/usr/bin:/bin");
    }

    let client = HivectlClient::lazy(None);
    let missing = client.joined_hives();
    assert!(matches!(missing, Err(HiveError::HivectlNotFound(_))), "{missing:?}");
    assert!(!AuthCapabilities::detect().await.supports("relay.start"));

    let bin = home.path().join(".local/bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(bin.join("hivectl"), HIVECTL).unwrap();
    let mode = std::fs::Permissions::from_mode(0o755);
    std::fs::set_permissions(bin.join("hivectl"), mode).unwrap();

    let hives = client.joined_hives().expect("hivectl is in ~/.local/bin");
    assert_eq!(hives[0].name, "bees");
    assert!(AuthCapabilities::detect().await.supports("relay.start"));
}
