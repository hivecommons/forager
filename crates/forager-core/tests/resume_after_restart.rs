//! A service that was lost and started again finds its relay paused, and has no
//! setup checks yet: the window sends them with Start and from two of its
//! pages. Resume works at once. The agreement is still needed.

use forager_core::hive::fake::FakeHiveClient;
use forager_core::hive::{Hive, RelayTask};
use forager_core::join::CONSENT_STATEMENT_NUMBER;
use forager_core::protocol::{AuthToken, Command, Event};
use forager_core::service::ServiceCommand;
use forager_core::service::relay::adopt_running;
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

/// hivectl with a paused relay for the hive `bees`, which has a task.
fn hivectl() -> Arc<FakeHiveClient> {
    let hive = FakeHiveClient::new();
    hive.add_joined_externally("bees", "https://hub.example.com");
    hive.start_relay_externally("bees");
    let mut status = hive.get_relay_status();
    status.current_task = Some(RelayTask {
        repository: "example/repo".into(),
        issue_or_pr: "#1".into(),
        started_at: "2026-07-24T10:00:00Z".into(),
        hold_deadline: None,
    });
    hive.set_relay_status(status);
    hive.relay_pause("bees").unwrap();
    Arc::new(hive)
}

/// A service that has just started and has looked for a relay. No setup checks
/// have come.
async fn started_again(hive: &Arc<FakeHiveClient>, dir: &Path, agreed: bool) -> ServiceStateMachine {
    let settings = dir.join("settings.json");
    let mut saved = json!({"start_at_login": false, "quota_reserve_percent": 20});
    if agreed {
        saved["consent"] = json!({"statement": CONSENT_STATEMENT_NUMBER, "given_at": 1_798_000_000});
    }
    std::fs::write(&settings, saved.to_string()).unwrap();
    let (tx, _rx) = broadcast::channel(16);
    let mut sm = ServiceStateMachine::new(AuthToken::new(), tx)
        .with_hive(hive.clone())
        .with_settings_file(settings);
    sm.finish_restore(hive.joined_hives()).await;
    let (client, reserve, tool) = sm.begin_adopt().unwrap();
    sm.finish_adopt(Ok(adopt_running(client.as_ref(), reserve, Some("bees"), &tool))).await;
    sm
}

fn mode(sm: &ServiceStateMachine) -> Value {
    serde_json::to_value(sm.current_state()).unwrap()["mode"].clone()
}

#[tokio::test]
async fn the_paused_relay_resumes() {
    let dir = tempfile::tempdir().unwrap();
    let hive = hivectl();
    let mut sm = started_again(&hive, dir.path(), true).await;
    assert_eq!(mode(&sm), "Paused");

    assert_eq!(send(&mut sm, json!({"type": "Resume"})).await, None);
    assert_eq!(mode(&sm), "Working");
    assert!(!hive.is_relay_paused(), "the task is still frozen");
}

#[tokio::test]
async fn resume_still_needs_the_agreement() {
    let dir = tempfile::tempdir().unwrap();
    let hive = hivectl();
    let mut sm = started_again(&hive, dir.path(), false).await;
    let checks = json!({
        "container_runtime": "Ok", "hivectl": "Ok", "github_signin": "Ok", "claude_signin": "Ok",
    });
    for checked in [false, true] {
        if checked {
            send(&mut sm, json!({"type": "UpdateSetup", "checks": checks})).await;
        }
        let refused = send(&mut sm, json!({"type": "Resume"})).await;
        assert_eq!(refused.as_deref(), Some("CONSENT_NEEDED"), "setup checked: {checked}");
        assert!(hive.is_relay_paused());
    }
}

/// A relay that is not running yet needs the checks, also beside one that is.
#[tokio::test]
async fn a_start_still_needs_the_setup_checks() {
    let dir = tempfile::tempdir().unwrap();
    let hive = hivectl();
    let mut sm = started_again(&hive, dir.path(), true).await;
    let docs = json!({"type": "Start", "relay": "docs"});
    assert_eq!(send(&mut sm, docs).await.as_deref(), Some("SETUP_INCOMPLETE"));

    hive.relay_stop("bees").unwrap();
    let mut sm = started_again(&hive, dir.path(), true).await;
    let own = json!({"type": "Start"});
    assert_eq!(send(&mut sm, own).await.as_deref(), Some("SETUP_INCOMPLETE"));
    assert!(hive.relay_starts().is_empty());
}
