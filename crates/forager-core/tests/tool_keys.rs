//! API keys of AI tools: kept in the desktop's password store, given to the
//! relay of that tool, and in nothing else Forager writes, prints or sends.
#![cfg(unix)]

use forager_core::hive::hivectl::HivectlClient;
use forager_core::hive::{Hive, HiveError};
use forager_core::keys::{FakeSecretStore, KeyError, Secret, SecretStore, SecretTool, ToolKeys};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// Made up.
const KEY: &str = "made-up-key-0123456789";
const NAME: &str = "OPENROUTER_API_KEY";

fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n[ \"$1\" = --probe ] && exit 0\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    // A forking test thread can make exec fail briefly with "text file busy".
    for _ in 0..500 {
        if std::process::Command::new(&path).arg("--probe").status().is_ok() {
            return path;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("{} cannot run", path.display());
}

fn keys(store: &Arc<FakeSecretStore>, dir: &Path) -> Arc<ToolKeys> {
    Arc::new(ToolKeys::new(store.clone(), dir.join("tool-keys.json")))
}

/// A hivectl that records each command line, and the key and AI tool a relay
/// start finds in its environment.
fn hivectl(dir: &Path, start: &str) -> String {
    let body = format!(
        r#"echo "$*" >> '{0}/argv'
case "$1 $2" in
"hives list") echo '{{"hives":[]}}' ;;
"relay start") echo "$3 ${{AGENT_BACKEND-none}} ${{{NAME}-none}}" >> '{0}/starts'; {start} ;;
*) exit 1 ;;
esac"#,
        dir.display()
    );
    script(dir, "hivectl", &body).display().to_string()
}

fn read(path: PathBuf) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

/// The relay of the tool the key is for gets it, a relay of another tool does
/// not, and it is on no command line.
#[test]
fn a_relay_start_gives_the_key_to_its_own_tool_only() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(FakeSecretStore::default());
    let keys = keys(&store, dir.path());
    keys.save("made-up", NAME, &Secret::new(format!(" {KEY}\n"))).unwrap();
    let client = HivectlClient::lazy(Some(hivectl(dir.path(), ":"))).with_tool_keys(keys.clone());

    client.relay_start_with_tool("bees", 20, None, "made-up", None, None).unwrap();
    client.relay_start_with_tool("bees", 20, None, "claude", None, None).unwrap();
    client.relay_start_step("bees", 20, None, "made-up", None, None).unwrap();
    keys.remove("made-up", NAME).unwrap();
    client.relay_start_with_tool("bees", 20, None, "made-up", None, None).unwrap();

    assert_eq!(
        read(dir.path().join("starts")),
        format!("bees made-up {KEY}\nbees none none\nbees made-up {KEY}\nbees made-up none\n")
    );
    assert!(!read(dir.path().join("argv")).contains(KEY));
}

/// A start that fails shows what hivectl said, without the key.
#[test]
fn a_key_hivectl_prints_is_hidden() {
    let dir = tempfile::tempdir().unwrap();
    let keys = keys(&Default::default(), dir.path());
    keys.save("made-up", NAME, &Secret::new(KEY)).unwrap();
    let fails = format!(r#"echo "Error: 401 for ${NAME}" >&2; exit 1"#);
    let client = HivectlClient::lazy(Some(hivectl(dir.path(), &fails))).with_tool_keys(keys);
    let error = client.relay_start_with_tool("bees", 20, None, "made-up", None, None).unwrap_err();
    let shown = format!("{error} {error:?} {:?}", error.to_reason());
    assert!(shown.contains("401 for [hidden]"), "{shown}");
    assert!(!shown.contains(KEY), "{shown}");
}

/// A relay does not start without a key that was saved for it.
#[test]
fn a_saved_key_that_is_gone_stops_the_start() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(FakeSecretStore::default());
    let keys = keys(&store, dir.path());
    keys.save("made-up", NAME, &Secret::new(KEY)).unwrap();
    let client = HivectlClient::lazy(Some(hivectl(dir.path(), ":"))).with_tool_keys(keys);
    store.wipe();
    let gone = client.relay_start_with_tool("bees", 20, None, "made-up", None, None).unwrap_err();
    assert!(gone.to_string().contains("Enter it again"), "{gone}");
    // Of this error the window shows the text, not only "Setup incomplete".
    assert!(matches!(gone, HiveError::HivectlFailed { .. }), "{gone:?}");
    store.set_broken(true);
    let broken = client.relay_start_with_tool("bees", 20, None, "made-up", None, None).unwrap_err();
    assert!(broken.to_string().contains("password store"), "{broken}");
    assert!(matches!(broken, HiveError::HivectlFailed { .. }), "{broken:?}");
    // Other tools do not need the store.
    client.relay_start_with_tool("bees", 20, None, "claude", None, None).unwrap();
    assert_eq!(read(dir.path().join("starts")), "bees none none\n");
}

/// Nor does one of a tool that cannot work without a key, when the key was
/// removed after the service had looked whether there is one. hivectl would hand
/// on the key in the contributor's own environment, which is for another server.
#[test]
fn a_tool_that_needs_a_key_does_not_start_without_one() {
    let dir = tempfile::tempdir().unwrap();
    let keys = keys(&Default::default(), dir.path());
    let client = HivectlClient::lazy(Some(hivectl(dir.path(), ":"))).with_tool_keys(keys);
    for tool in ["openrouter", "bob"] {
        let refused = client.relay_start_with_tool("bees", 20, None, tool, None, None).unwrap_err();
        assert!(refused.to_string().contains("Enter it again in Preferences"), "{refused}");
    }
    // One that works without a key starts.
    client.relay_start_with_tool("bees", 20, None, "litellm", None, None).unwrap();
    assert_eq!(read(dir.path().join("starts")), "bees litellm none\n");
}

#[test]
fn what_is_not_a_key_for_a_tool_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let keys = keys(&Default::default(), dir.path());
    for (tool, name, key) in [
        ("made-up", "LD_PRELOAD", KEY),
        ("made-up", "PATH", KEY),
        ("made up", NAME, KEY),
        ("", NAME, KEY),
        ("made-up", NAME, "  "),
        ("made-up", NAME, "two words"),
        ("made-up", NAME, "zero\0byte"),
        ("made-up", NAME, "k\u{e9}y"),
    ] {
        let refused = keys.save(tool, name, &Secret::new(key)).unwrap_err();
        assert!(matches!(refused, KeyError::Refused(_)), "{tool} {name}: {refused:?}");
    }
    let long = Secret::new("k".repeat(4097));
    assert!(keys.save("made-up", NAME, &long).is_err());
    assert!(keys.names().is_empty());
}

/// `secret-tool` is given the key on stdin, and its exit codes are told apart.
#[test]
fn the_password_store_gets_the_key_on_stdin() {
    let dir = tempfile::tempdir().unwrap();
    let body = format!(
        r#"echo "$*" >> '{0}/argv'
case "$1" in
store) cat > '{0}/kept' ;;
lookup) [ -e '{0}/kept' ] || exit 1; cat '{0}/kept' ;;
clear) rm '{0}/kept' 2>/dev/null || exit 1 ;;
esac"#,
        dir.path().display()
    );
    let tool = SecretTool::with_program(script(dir.path(), "secret-tool", &body), Duration::from_secs(10));
    assert_eq!(tool.get("made-up", NAME), Ok(None));
    tool.set("made-up", NAME, &Secret::new(KEY)).unwrap();
    assert_eq!(tool.get("made-up", NAME), Ok(Some(Secret::new(KEY))));
    tool.remove("made-up", NAME).unwrap();
    tool.remove("made-up", NAME).unwrap();
    assert_eq!(tool.get("made-up", NAME), Ok(None));
    let argv = read(dir.path().join("argv"));
    assert!(argv.contains("lookup app io.github.hivecommons.Forager tool made-up name OPENROUTER_API_KEY"), "{argv}");
    assert!(!argv.contains(KEY), "{argv}");
}

/// A desktop without a password store, and one that waits to be unlocked.
#[test]
fn a_store_that_does_not_work_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let missing = SecretTool::with_program(dir.path().join("none"), Duration::from_secs(5));
    let text = missing.set("made-up", NAME, &Secret::new(KEY)).unwrap_err().to_string();
    assert!(text.contains("libsecret"), "{text}");
    let failing = script(dir.path(), "failing", "echo 'no such collection' >&2; exit 1");
    let failing = SecretTool::with_program(failing, Duration::from_secs(5));
    for text in [
        failing.get("made-up", NAME).unwrap_err().to_string(),
        failing.remove("made-up", NAME).unwrap_err().to_string(),
    ] {
        assert!(text.contains("no such collection"), "{text}");
    }
    let slow = script(dir.path(), "slow", "exec sleep 30");
    let slow = SecretTool::with_program(slow, Duration::from_millis(200));
    let text = slow.get("made-up", NAME).unwrap_err().to_string();
    assert!(text.contains("Unlock it"), "{text}");
}

/// A client that starts relays with limits gives them their keys too.
#[test]
fn a_relay_with_limits_still_gets_its_key() {
    let dir = tempfile::tempdir().unwrap();
    let keys = keys(&Default::default(), dir.path());
    keys.save("made-up", NAME, &Secret::new(KEY)).unwrap();
    let client = HivectlClient::lazy(Some(hivectl(dir.path(), ":"))).with_tool_keys(keys);
    let limited = client.with_limits(Default::default()).unwrap();
    limited.relay_start_with_tool("bees", 20, None, "made-up", None, None).unwrap();
    assert_eq!(read(dir.path().join("starts")), format!("bees made-up {KEY}\n"));
}
