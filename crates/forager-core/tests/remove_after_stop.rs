//! Removing a relay that runs stops it first. What happens after that can still
//! fail, and the window has to hear that the relay does not run any more.

use forager_core::hive::fake::FakeHiveClient;
use forager_core::hive::{Hive, HiveError};
use forager_core::join::CONSENT_STATEMENT_NUMBER;
use forager_core::protocol::{AuthToken, Command, Event};
use forager_core::service::ServiceCommand;
use forager_core::service::state_machine::ServiceStateMachine;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use tokio::sync::broadcast;

/// What the window hears after `command`: the last state, and the code of the
/// error.
async fn heard(sm: &mut ServiceStateMachine, command: Value) -> (Option<Value>, Option<String>) {
    let command: Command = serde_json::from_value(command).unwrap();
    let events = sm.handle_command(ServiceCommand::from(command)).await;
    let (mut state, mut error) = (None, None);
    for event in events.expect("the window hears only the error") {
        match event {
            Event::State(now) => state = Some(serde_json::to_value(now).unwrap()),
            Event::Error { code, .. } => error = Some(code),
            _ => {}
        }
    }
    (state, error)
}

/// A service with the relay `docs` running for the hive `bees`.
async fn service(hive: &Arc<FakeHiveClient>, dir: &Path) -> ServiceStateMachine {
    let (tx, _rx) = broadcast::channel(16);
    let mut sm = ServiceStateMachine::new(AuthToken::new(), tx)
        .with_hive(hive.clone())
        .with_settings_file(dir.join("settings.json"));
    for command in [
        json!({"type": "UpdateSetup", "checks": {
            "container_runtime": "Ok", "hivectl": "Ok", "github_signin": "Ok", "claude_signin": "Ok",
        }}),
        json!({"type": "JoinHive", "hub": "https://hub.example.com", "hive": "bees"}),
        json!({"type": "GiveConsent", "statement": CONSENT_STATEMENT_NUMBER}),
        json!({"type": "AddRelay", "name": "docs", "role": "reviewer",
            "model": "claude-opus-5-5", "effort": "high"}),
        json!({"type": "Start", "relay": "docs"}),
    ] {
        assert_eq!(heard(&mut sm, command.clone()).await.1, None, "{command}");
    }
    let running = serde_json::to_value(sm.current_state()).unwrap();
    assert_eq!(running["relays"][0]["name"], "docs");
    sm
}

fn remove() -> Value {
    json!({"type": "RemoveRelay", "name": "docs"})
}

/// The names of the relays that `state` shows as running.
fn running(state: Option<Value>) -> Vec<String> {
    let state = state.expect("the window is not told that docs was stopped");
    let rows = state["relays"].as_array().cloned().unwrap_or_default();
    rows.iter().map(|row| row["name"].as_str().unwrap().to_string()).collect()
}

#[tokio::test]
async fn a_relay_that_hivectl_does_not_remove_is_shown_as_stopped() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    let mut sm = service(&hive, dir.path()).await;
    hive.set_fail("hive_remove_relay", HiveError::Other("hivectl refused".into()));

    let (state, error) = heard(&mut sm, remove()).await;
    assert_eq!(hive.relay_status("docs").unwrap().status, "stopped");
    assert_eq!(running(state), [""; 0]);
    assert_eq!(error.as_deref(), Some("REMOVE_RELAY_FAILED"));
}

#[tokio::test]
async fn a_relay_that_is_removed_is_gone_also_when_that_cannot_be_saved() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    let mut sm = service(&hive, dir.path()).await;
    // The settings cannot be written: a folder has their name.
    let settings = dir.path().join("settings.json");
    std::fs::remove_file(&settings).unwrap();
    std::fs::create_dir(&settings).unwrap();

    let (state, error) = heard(&mut sm, remove()).await;
    assert_eq!(hive.relay_removes(), ["docs"]);
    assert_eq!(running(state), [""; 0]);
    assert_eq!(error.as_deref(), Some("command_failed"));
}
