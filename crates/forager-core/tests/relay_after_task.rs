//! What each row of the relays says about a stop that waits for a task.

use forager_core::hive::fake::FakeHiveClient;
use forager_core::hive::{Hive, RelayModel, RelayTask};
use forager_core::join::CONSENT_STATEMENT_NUMBER;
use forager_core::protocol::{AuthToken, Command};
use forager_core::service::ServiceCommand;
use forager_core::service::state_machine::ServiceStateMachine;
use serde_json::{Value, json};
use std::sync::Arc;
use tokio::sync::broadcast;

/// Send `command` as the window writes it. The answer is what each relay does
/// once its task is done.
async fn send(sm: &mut ServiceStateMachine, command: Value) -> Vec<(String, Value)> {
    let command: Command = serde_json::from_value(command).unwrap();
    sm.handle_command(ServiceCommand::from(command)).await.unwrap();
    let state = serde_json::to_value(sm.current_state()).unwrap();
    let rows = state["relays"].as_array().cloned().unwrap_or_default();
    rows.iter().map(|row| (row["name"].as_str().unwrap().into(), row["after_task"].clone())).collect()
}

fn rows(bees: Value, docs: Value) -> Vec<(String, Value)> {
    vec![("bees".into(), bees), ("docs".into(), docs)]
}

#[tokio::test]
async fn only_the_relay_that_stops_after_its_task_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    let model = RelayModel { model: "claude-opus-5-5", effort: "high" };
    let mut sm = ServiceStateMachine::new(AuthToken::new(), broadcast::channel(16).0)
        .with_hive(hive.clone())
        .with_settings_file(dir.path().join("settings.json"));
    let checks = json!({
        "container_runtime": "Ok", "hivectl": "Ok", "github_signin": "Ok", "claude_signin": "Ok",
    });
    send(&mut sm, json!({"type": "UpdateSetup", "checks": checks})).await;
    send(&mut sm, json!({"type": "JoinHive", "hub": "https://hub.example.com", "hive": "bees"})).await;
    send(&mut sm, json!({"type": "GiveConsent", "statement": CONSENT_STATEMENT_NUMBER})).await;
    hive.hive_add_relay("bees", "docs", "claude", model).unwrap();
    let mut working = hive.get_relay_status();
    working.status = "working".into();
    working.current_task = Some(RelayTask {
        repository: "example/repo".into(),
        issue_or_pr: "#1".into(),
        started_at: "2026-12-24T10:00:00Z".into(),
        hold_deadline: None,
    });
    for name in ["bees", "docs"] {
        hive.set_named_relay_status(name, working.clone());
    }
    send(&mut sm, json!({"type": "Start"})).await;
    let shown = send(&mut sm, json!({"type": "Start", "relay": "docs"})).await;
    assert_eq!(shown, rows(Value::Null, Value::Null));

    let stop = |relay: &str| json!({"type": "Quit", "relay": relay, "finish_first": true});
    assert_eq!(send(&mut sm, stop("docs")).await, rows(Value::Null, json!("Stop")));
    // The hive's own relay takes no new tasks, and goes on.
    let shown = send(&mut sm, json!({"type": "NoNewTasks"})).await;
    assert_eq!(shown, rows(Value::Null, json!("Stop")));
    let shown = send(&mut sm, json!({"type": "Quit", "finish_first": true})).await;
    assert_eq!(shown, rows(json!("Stop"), json!("Stop")));
    let shown = send(&mut sm, json!({"type": "KeepContributing"})).await;
    assert_eq!(shown, rows(Value::Null, Value::Null));
}
