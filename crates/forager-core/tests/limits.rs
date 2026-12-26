//! The memory and CPU limits of a relay: defaults for every hive, and a hive's
//! own. The tests talk to the service the way the window does, in JSON.

use forager_core::hive::Hive;
use forager_core::hive::fake::FakeHiveClient;
use forager_core::protocol::{AuthToken, Command, Event};
use forager_core::service::ServiceCommand;
use forager_core::service::state_machine::ServiceStateMachine;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use tokio::sync::broadcast;

/// A service that starts over the settings in `dir`.
async fn service(hive: &Arc<FakeHiveClient>, dir: &Path) -> ServiceStateMachine {
    let (tx, _rx) = broadcast::channel(16);
    let mut sm = ServiceStateMachine::new(AuthToken::new(), tx)
        .with_hive(hive.clone())
        .with_settings_file(dir.join("settings.json"));
    sm.finish_restore(hive.joined_hives()).await;
    sm
}

/// Send `command`. The answer is the defaults and the hive's own limits after
/// it, and the code of the error it was refused with, if it was.
async fn send(sm: &mut ServiceStateMachine, command: Value) -> (Value, Value, Option<String>) {
    let command: Command = serde_json::from_value(command.clone())
        .unwrap_or_else(|e| panic!("the service does not know the command {command}: {e}"));
    let events = sm.handle_command(ServiceCommand::from(command)).await.unwrap();
    let refused = events.into_iter().find_map(|event| match event {
        Event::Error { code, .. } => Some(code),
        _ => None,
    });
    let (defaults, own) = shown(sm);
    (defaults, own, refused)
}

/// The defaults and the hive's own limits in the state the window gets.
fn shown(sm: &ServiceStateMachine) -> (Value, Value) {
    let state = serde_json::to_value(sm.current_state()).unwrap();
    (state["default_limits"].clone(), state["hive_limits"].clone())
}

fn join(hive: &str) -> Value {
    json!({"type": "JoinHive", "hub": "https://hub.example.com", "hive": hive})
}

fn set(hive: Option<&str>, limits: Value) -> Value {
    json!({"type": "SetLimits", "hive": hive, "limits": limits})
}

#[tokio::test]
async fn a_hive_keeps_its_own_limits_beside_the_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    let mut sm = service(&hive, dir.path()).await;
    let defaults = json!({"memory_gb": 6, "cpus": 3});
    let own = json!({"memory_gb": 8});
    let none = json!({});

    let now = send(&mut sm, set(None, defaults.clone())).await;
    assert_eq!(now, (defaults.clone(), none.clone(), None));
    send(&mut sm, join("bees")).await;
    let now = send(&mut sm, set(Some("bees"), own.clone())).await;
    assert_eq!(now, (defaults.clone(), own.clone(), None));
    // Another hive has none, and the first one keeps its own.
    let now = send(&mut sm, join("wasps")).await;
    assert_eq!(now, (defaults.clone(), none.clone(), None));
    let now = send(&mut sm, join("bees")).await;
    assert_eq!(now, (defaults.clone(), own.clone(), None));

    // They are there after a restart, until the hive goes back to the defaults.
    let mut again = service(&hive, dir.path()).await;
    assert_eq!(shown(&again), (defaults.clone(), own));
    let now = send(&mut again, set(Some("bees"), none.clone())).await;
    assert_eq!(now, (defaults, none, None));
}

#[tokio::test]
async fn limits_that_cannot_be_used_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let mut sm = service(&Arc::new(FakeHiveClient::new()), dir.path()).await;
    send(&mut sm, join("bees")).await;
    let none = json!({});
    for (hive, limits, code) in [
        (Some("wasps"), json!({"cpus": 3}), "LIMITS_NOT_JOINED"),
        (Some("bees"), json!({"cpus": 0}), "INVALID_LIMITS"),
        (None, json!({"memory_gb": 0}), "INVALID_LIMITS"),
    ] {
        let now = send(&mut sm, set(hive, limits)).await;
        assert_eq!(now, (none.clone(), none.clone(), Some(code.to_string())));
    }
    // The settings file does not mention limits until one is chosen.
    let written = std::fs::read_to_string(dir.path().join("settings.json")).unwrap();
    assert!(!written.contains("limits"), "{written}");
}

#[tokio::test]
async fn limits_that_cannot_be_saved_are_not_used() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    let mut sm = service(&hive, dir.path()).await;
    let defaults = json!({"memory_gb": 6});
    let own = json!({"cpus": 3});
    send(&mut sm, set(None, defaults.clone())).await;
    send(&mut sm, join("bees")).await;
    send(&mut sm, set(Some("bees"), own.clone())).await;

    // Settings are written through this name, so a directory there stops it.
    let blocker = dir.path().join("settings.json.tmp");
    std::fs::create_dir(&blocker).unwrap();
    for target in [None, Some("bees")] {
        let command: Command =
            serde_json::from_value(set(target, json!({"memory_gb": 9}))).unwrap();
        let answer = sm.handle_command(ServiceCommand::from(command)).await;
        assert!(answer.is_err(), "{target:?}");
    }
    std::fs::remove_dir(&blocker).unwrap();

    // The next change that is saved carries the earlier limits, not those.
    let now = send(&mut sm, join("wasps")).await;
    assert_eq!(now, (defaults.clone(), json!({}), None));
    let now = send(&mut sm, join("bees")).await;
    assert_eq!(now, (defaults.clone(), own.clone(), None));
    let again = service(&hive, dir.path()).await;
    assert_eq!(shown(&again), (defaults, own));
}
