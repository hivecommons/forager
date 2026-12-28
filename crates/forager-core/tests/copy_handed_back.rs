//! A copy of a relay whose task was paused too long hands the task back and
//! ends. Its relay says so, as for a copy that ended in any other way.

use forager_core::hive::fake::FakeHiveClient;
use forager_core::hive::{Hive, RelayStatus};
use forager_core::join::CONSENT_STATEMENT_NUMBER;
use forager_core::protocol::{AuthToken, Command, Event};
use forager_core::service::ServiceCommand;
use forager_core::service::state_machine::ServiceStateMachine;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::broadcast;

async fn send(sm: &mut ServiceStateMachine, command: Value) {
    let shown = command.to_string();
    let command: Command = serde_json::from_value(command).unwrap();
    let events = sm.handle_command(ServiceCommand::from(command)).await.unwrap();
    let refused = events.iter().find(|event| matches!(event, Event::Error { .. }));
    assert!(refused.is_none(), "{shown}: {refused:?}");
}

#[tokio::test]
async fn a_copy_that_was_handed_back_is_named_at_its_relay() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    let now = Arc::new(Mutex::new(Instant::now()));
    let clock = now.clone();
    let mut sm = ServiceStateMachine::new(AuthToken::new(), broadcast::channel(16).0)
        .with_hive(hive.clone())
        .with_settings_file(dir.path().join("settings.json"))
        .with_clock(Arc::new(move || *clock.lock().unwrap()));
    let checks = json!({
        "container_runtime": "Ok", "hivectl": "Ok", "github_signin": "Ok", "claude_signin": "Ok",
    });
    for command in [
        json!({"type": "UpdateSetup", "checks": checks}),
        json!({"type": "JoinHive", "hub": "https://hub.example.com", "hive": "bees"}),
        json!({"type": "GiveConsent", "statement": CONSENT_STATEMENT_NUMBER}),
        json!({"type": "EditRelay", "name": "bees", "copies": 2}),
        json!({"type": "Start"}),
        json!({"type": "Start", "relay": "bees.2"}),
    ] {
        send(&mut sm, command).await;
    }
    let mut status = serde_json::to_value(hive.get_relay_status()).unwrap();
    status["status"] = json!("working");
    status["current_task"] = json!({
        "repository": "example/repo", "issue_or_pr": "7", "started_at": "2026-12-26T10:00:00Z",
    });
    let status: RelayStatus = serde_json::from_value(status).unwrap();
    for relay in ["bees", "bees.2"] {
        hive.set_named_relay_status(relay, status.clone());
    }
    hive.wait(Duration::from_secs(15));
    sm.poll_relay().await;
    send(&mut sm, json!({"type": "Pause", "relay": "bees.2"})).await;

    // Close to the 30 minutes that the hive holds a paused task.
    *now.lock().unwrap() += Duration::from_secs(26 * 60);
    hive.wait(Duration::from_secs(15));
    sm.poll_relay().await;

    let state = serde_json::to_value(sm.current_state()).unwrap();
    let names: Vec<_> = state["relays"].as_array().unwrap().iter().map(|row| &row["name"]).collect();
    assert_eq!(names, ["bees"], "the copy ended");
    assert_eq!(
        state["copies_short"],
        json!({"bees": "bees 2 stopped: Paused too long; the task was handed back to the hive."})
    );
}
