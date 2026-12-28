//! "Keep contributing" for one relay takes back the stop of that relay alone.

use forager_core::hive::fake::FakeHiveClient;
use forager_core::hive::{Hive, RelayModel, RelayTask};
use forager_core::join::CONSENT_STATEMENT_NUMBER;
use forager_core::protocol::{AuthToken, Command, Event};
use forager_core::service::ServiceCommand;
use forager_core::service::state_machine::ServiceStateMachine;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use tokio::sync::broadcast;

/// Send `command` as the window writes it. The answer is the code of the error
/// it was refused with, if it was.
async fn send(sm: &mut ServiceStateMachine, command: Value) -> Option<String> {
    let command: Command = serde_json::from_value(command).unwrap();
    let events = sm.handle_command(ServiceCommand::from(command)).await.unwrap();
    events.into_iter().find_map(|event| match event {
        Event::Error { code, .. } => Some(code),
        _ => None,
    })
}

async fn keep(sm: &mut ServiceStateMachine, relay: &str) -> Option<String> {
    send(sm, json!({"type": "KeepContributing", "relay": relay})).await
}

/// What Forager does after the tasks, and then the same of each relay.
fn waits(sm: &ServiceStateMachine) -> Vec<Value> {
    let state = serde_json::to_value(sm.current_state()).unwrap();
    let rows = state["relays"].as_array().unwrap().iter();
    let each = rows.map(|row| row["after_task"].clone());
    std::iter::once(state["after_task"].clone()).chain(each).collect()
}

/// The hive's own relay `bees`, and `docs` and `scan` beside it, all with a task.
async fn three_at_work(dir: &Path) -> ServiceStateMachine {
    let hive = Arc::new(FakeHiveClient::new());
    let model = RelayModel { model: "claude-opus-5-5", effort: "high" };
    let mut sm = ServiceStateMachine::new(AuthToken::new(), broadcast::channel(16).0)
        .with_hive(hive.clone())
        .with_settings_file(dir.join("settings.json"));
    let checks = json!({
        "container_runtime": "Ok", "hivectl": "Ok", "github_signin": "Ok", "claude_signin": "Ok",
    });
    send(&mut sm, json!({"type": "UpdateSetup", "checks": checks})).await;
    send(&mut sm, json!({"type": "JoinHive", "hub": "https://hub.example.com", "hive": "bees"})).await;
    send(&mut sm, json!({"type": "GiveConsent", "statement": CONSENT_STATEMENT_NUMBER})).await;
    let mut working = hive.get_relay_status();
    working.status = "working".into();
    working.current_task = Some(RelayTask {
        repository: "example/repo".into(),
        issue_or_pr: "#1".into(),
        started_at: "2026-12-24T10:00:00Z".into(),
        hold_deadline: None,
    });
    hive.set_named_relay_status("bees", working.clone());
    assert_eq!(send(&mut sm, json!({"type": "Start"})).await, None);
    for name in ["docs", "scan"] {
        hive.hive_add_relay("bees", name, "claude", model).unwrap();
        hive.set_named_relay_status(name, working.clone());
        assert_eq!(send(&mut sm, json!({"type": "Start", "relay": name})).await, None);
    }
    sm
}

#[tokio::test]
async fn the_other_relays_still_stop_after_their_tasks() {
    let dir = tempfile::tempdir().unwrap();
    let mut sm = three_at_work(dir.path()).await;
    send(&mut sm, json!({"type": "Quit", "finish_first": true})).await;
    let stop = json!("Stop");
    assert_eq!(waits(&sm), [&stop, &stop, &stop, &stop].map(Value::clone));

    assert_eq!(keep(&mut sm, "docs").await, None);
    assert_eq!(waits(&sm), [stop.clone(), stop.clone(), Value::Null, stop.clone()]);
    // The hive's own relay goes by its name.
    assert_eq!(keep(&mut sm, "bees").await, None);
    assert_eq!(waits(&sm), [stop.clone(), Value::Null, Value::Null, stop]);
    assert_eq!(keep(&mut sm, "other").await.as_deref(), Some("NO_RELAY"));
    assert_eq!(keep(&mut sm, "scan").await, None);
    assert_eq!(waits(&sm), [const { Value::Null }; 4]);
}

#[tokio::test]
async fn one_relay_that_goes_on_keeps_forager_open() {
    let dir = tempfile::tempdir().unwrap();
    let mut sm = three_at_work(dir.path()).await;
    send(&mut sm, json!({"type": "Exit", "finish_first": true})).await;
    assert_eq!(waits(&sm)[0], "Quit");
    assert_eq!(keep(&mut sm, "docs").await, None);
    let stop = json!("Stop");
    assert_eq!(waits(&sm), [stop.clone(), stop.clone(), Value::Null, stop]);
}
