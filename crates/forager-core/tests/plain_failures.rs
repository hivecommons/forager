//! What a page says about a failure starts with the failure, not with the name
//! that Forager's code has for that kind of failure.

use forager_core::hive::HiveError;
use forager_core::hive::fake::FakeHiveClient;
use forager_core::join::CONSENT_STATEMENT_NUMBER;
use forager_core::protocol::{AuthToken, Command, Event};
use forager_core::service::ServiceCommand;
use forager_core::service::state_machine::ServiceStateMachine;
use serde_json::{Value, json};
use std::sync::Arc;
use tokio::sync::broadcast;

/// The error that the window hears after `command`: its code and its text.
async fn error(sm: &mut ServiceStateMachine, command: Value) -> Option<(String, String)> {
    let command: Command = serde_json::from_value(command).unwrap();
    let events = sm.handle_command(ServiceCommand::from(command)).await.unwrap();
    events.into_iter().find_map(|event| match event {
        Event::Error { code, text } => Some((code, text)),
        _ => None,
    })
}

fn service() -> ServiceStateMachine {
    let (tx, _rx) = broadcast::channel(16);
    ServiceStateMachine::new(AuthToken::new(), tx)
}

fn join() -> Value {
    json!({"type": "JoinHive", "hub": "https://hub.example.com", "hive": "bees"})
}

#[tokio::test]
async fn a_relay_that_cannot_be_added_says_why_and_nothing_before_it() {
    const WHY: &str = "hivectl adds a relay only for an AI tool that is installed on this \
                       computer, and it did not find codex. Install it, then add the relay again";
    let dir = tempfile::tempdir().unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    let mut sm =
        service().with_hive(hive.clone()).with_settings_file(dir.path().join("settings.json"));
    for command in [
        json!({"type": "UpdateSetup", "checks": {
            "container_runtime": "Ok", "hivectl": "Ok", "github_signin": "Ok", "claude_signin": "Ok",
        }}),
        join(),
        json!({"type": "GiveConsent", "statement": CONSENT_STATEMENT_NUMBER}),
    ] {
        assert_eq!(error(&mut sm, command.clone()).await, None, "{command}");
    }
    hive.set_fail("hive_add_relay", HiveError::Other(WHY.into()));

    let add = json!({"type": "AddRelay", "name": "docs", "role": "reviewer",
        "model": "claude-opus-5-5", "effort": "high"});
    assert_eq!(error(&mut sm, add).await, Some(("ADD_RELAY_FAILED".into(), WHY.into())));
}

#[tokio::test]
async fn a_join_without_hivectl_says_what_to_do_and_nothing_before_it() {
    assert_eq!(
        error(&mut service(), join()).await,
        Some(("JOIN_FAILED".into(), "Install hivectl to join a hive.".into()))
    );
}
