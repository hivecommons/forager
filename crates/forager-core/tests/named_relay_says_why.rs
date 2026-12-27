//! What the service tells about a relay from Your relays that did not start is
//! as much as about the hive's own.

use forager_core::hive::HiveError;
use forager_core::hive::fake::FakeHiveClient;
use forager_core::join::CONSENT_STATEMENT_NUMBER;
use forager_core::protocol::{AuthToken, Command, Event};
use forager_core::service::ServiceCommand;
use forager_core::service::state_machine::ServiceStateMachine;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use tokio::sync::broadcast;

async fn send(sm: &mut ServiceStateMachine, command: Value) -> Vec<Event> {
    let command: Command = serde_json::from_value(command).unwrap();
    sm.handle_command(ServiceCommand::from(command)).await.unwrap()
}

/// The texts of the errors in `events`.
fn errors(events: Vec<Event>) -> Vec<String> {
    let text = |event| match event {
        Event::Error { text, .. } => Some(text),
        _ => None,
    };
    events.into_iter().filter_map(text).collect()
}

/// A service for the hive `bees` with the saved relay `docs`, which asks for a
/// role.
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
    ] {
        assert_eq!(errors(send(&mut sm, command.clone()).await), [""; 0], "{command}");
    }
    sm
}

fn start_docs() -> Value {
    json!({"type": "Start", "relay": "docs"})
}

fn refuse(hive: &FakeHiveClient, stderr: &str) {
    let command = "hivectl relay start docs".into();
    hive.set_fail("relay_start", HiveError::HivectlFailed { command, code: 1, stderr: stderr.into() });
}

#[tokio::test]
async fn a_start_that_fails_says_what_hivectl_said() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    let mut sm = service(&hive, dir.path()).await;
    refuse(&hive, "Error: storing blob to file: no space left on device");
    assert_eq!(
        errors(send(&mut sm, start_docs()).await),
        ["The relay could not be started. Error: storing blob to file: no space left on device"]
    );
}

#[tokio::test]
async fn a_sign_in_that_is_missing_is_named() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    let mut sm = service(&hive, dir.path()).await;
    hive.set_fail("relay_start", HiveError::LoginExpired { which: "github".into() });
    let told = errors(send(&mut sm, start_docs()).await);
    assert_eq!(told.len(), 1);
    assert!(told[0].starts_with("GitHub login expired. "), "{told:?}");
}
