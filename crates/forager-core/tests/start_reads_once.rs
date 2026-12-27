//! A relay start that takes long asks hivectl again every ten seconds. What it
//! hands on is read once, before the first question: hivectl's supervisor has
//! it since then, so a password store that locks meanwhile ends nothing.
#![cfg(unix)]

use forager_core::hive::hivectl::HivectlClient;
use forager_core::hive::RelayModel;
use forager_core::keys::{KeyError, Secret, SecretStore, ToolKeys};
use forager_core::service::relay::{Relay, StartWatch};
use forager_core::state::Capabilities;
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// Made up.
const KEY: &str = "made-up-key-0123456789";
const NAME: &str = "OPENROUTER_API_KEY";

/// A password store that is locked after it has been read `reads` times.
struct LocksAfter {
    reads: usize,
    read: AtomicUsize,
}

impl SecretStore for LocksAfter {
    fn get(&self, _tool: &str, _name: &str) -> Result<Option<Secret>, KeyError> {
        if self.read.fetch_add(1, Ordering::Relaxed) < self.reads {
            Ok(Some(Secret::new(KEY)))
        } else {
            Err(KeyError::Store("the store is locked".into()))
        }
    }
    fn set(&self, _tool: &str, _name: &str, _value: &Secret) -> Result<(), KeyError> {
        Ok(())
    }
    fn remove(&self, _tool: &str, _name: &str) -> Result<(), KeyError> {
        Ok(())
    }
}

/// A hive that says its version to everyone who asks. Its address.
fn hive() -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for mut client in listener.incoming().flatten() {
            let _ = client.read(&mut [0; 4096]);
            let body = r#"{"api_version":"6.0.0"}"#;
            let length = body.len();
            let _ = write!(
                client,
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {length}\r\nconnection: close\r\n\r\n{body}"
            );
        }
    });
    address
}

/// A hivectl whose first `relay start` is still downloading the relay's
/// container image when its wait is over. The second one finds the relay
/// started. Each writes down the key it was given. `list` is what `hives list`
/// does after the first of them.
fn hivectl(dir: &Path, list: &str) -> String {
    let path = dir.join("hivectl");
    let script = format!(
        r#"#!/bin/sh
case "$1 $2" in
"hives list") if [ -e '{0}/starts' ]; then {list}; fi
    echo '[{{"name":"bees","hub":"{1}","active":true}}]' ;;
"relay start") echo "${{{NAME}-none}}" >> '{0}/starts'
    if [ "$(wc -l < '{0}/starts')" -lt 2 ]; then
        echo 'Error: start relay bees: its supervisor is still starting it' >&2
        echo 'Pulling ghcr.io/hivecommons/hive-contributor:candidate (podman)...' >&2
        exit 1
    fi ;;
"relay status") echo '{{"schema":"hive.relay.status/v1","name":"bees","hive":"bees","state":"idle",
    "reason":"no_work","isolation":{{"runtime":"podman","rootless":true}},"task":null}}' ;;
esac
"#,
        dir.display(),
        hive(),
    );
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    // A forking test thread can make exec fail briefly with "text file busy".
    // Without arguments the script does nothing.
    for _ in 0..500 {
        if std::process::Command::new(&path).status().is_ok() {
            return path.display().to_string();
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("{} cannot run", path.display());
}

/// Start a relay of Pi with a saved key. The store can be read `reads` times.
/// What the start ended with, and the keys hivectl was given.
fn start(reads: usize, list: &str) -> (Result<(), String>, String) {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(LocksAfter { reads, read: AtomicUsize::new(0) });
    let keys = Arc::new(ToolKeys::new(store, dir.path().join("tool-keys.json")));
    keys.save("pi", NAME, &Secret::new(KEY)).unwrap();
    let client = HivectlClient::lazy(Some(hivectl(dir.path(), list))).with_tool_keys(keys);
    let capabilities = Capabilities { hivectl_relay_control: true, ..Capabilities::default() };
    let watch = StartWatch::new(tokio::sync::mpsc::unbounded_channel().0);
    let model = Some(RelayModel { model: "gpt-6.3-astra", effort: "high" });
    let started = Relay::start_watched(
        &client, &capabilities, "bees", 20, None, "pi", model, Some(3), Some(&watch),
    );
    let started = started.map(|_| ()).map_err(|reason| format!("{reason:?}"));
    (started, std::fs::read_to_string(dir.path().join("starts")).unwrap_or_default())
}

/// The second question has the key too: should the supervisor be gone by then,
/// hivectl starts the relay anew.
#[test]
fn a_store_that_locks_during_the_download_does_not_end_the_start() {
    let (started, given) = start(1, ":");
    assert_eq!(started, Ok(()));
    assert_eq!(given, format!("{KEY}\n{KEY}\n"));
}

#[test]
fn a_hive_list_that_fails_during_the_download_does_not_end_the_start() {
    let (started, _) = start(usize::MAX, "echo 'Error: try again' >&2; exit 1");
    assert_eq!(started, Ok(()));
}

/// A store that is locked from the start still starts nothing.
#[test]
fn a_store_that_is_locked_before_the_start_ends_it() {
    let (started, given) = start(0, ":");
    assert!(started.as_ref().is_err_and(|why| why.contains("password store")), "{started:?}");
    assert_eq!(given, "");
}
