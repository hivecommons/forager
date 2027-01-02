//! hivectl can end a relay's container and start a new one, as an update it
//! makes by itself does (`relay start --auto-update`). The relay's supervisor
//! keeps running and brings it back, so a check in between must not read that
//! as a relay that ended.

use forager_core::hive::fake::FakeHiveClient;
use forager_core::hive::{Hive, RelayStatus, STILL_STARTING};
use forager_core::join::CONSENT_STATEMENT_NUMBER;
use forager_core::protocol::{AuthToken, Command, Event};
use forager_core::service::relay::RESTART_LIMIT;
use forager_core::service::ServiceCommand;
use forager_core::service::state_machine::ServiceStateMachine;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use tokio::sync::broadcast;

/// Send `command` as the window writes it.
async fn send(sm: &mut ServiceStateMachine, command: Value) {
    let shown = command.to_string();
    let command: Command = serde_json::from_value(command).unwrap();
    for event in sm.handle_command(ServiceCommand::from(command)).await.unwrap() {
        assert!(!matches!(event, Event::Error { .. }), "{shown}: {event:?}");
    }
}

/// A service whose hive's own relay works on a task.
async fn working(hive: &Arc<FakeHiveClient>, dir: &Path) -> ServiceStateMachine {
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
        json!({"type": "Start"}),
    ] {
        send(&mut sm, command).await;
    }
    hive.set_relay_status(works(hive));
    sm.poll_relay().await;
    sm
}

/// What hivectl says about a relay that works on a task.
fn works(hive: &FakeHiveClient) -> RelayStatus {
    let mut status = serde_json::to_value(hive.get_relay_status()).unwrap();
    status["status"] = json!("working");
    status["idle_reason"] = Value::Null;
    status["current_task"] = json!({
        "repository": "example/repo", "issue_or_pr": "7", "started_at": "2026-12-26T10:00:00Z",
    });
    serde_json::from_value(status).unwrap()
}

/// hivectl ends the relay's container and starts a new one, as an update it
/// makes by itself does: the supervisor keeps running.
fn restarts(hive: &FakeHiveClient) {
    let mut restarting = hive.get_relay_status();
    restarting.status = "stopped".into();
    restarting.idle_reason = Some(STILL_STARTING.into());
    restarting.current_task = None;
    hive.set_relay_status(restarting);
}

/// The state, as the window reads it.
fn state(sm: &ServiceStateMachine) -> Value {
    serde_json::to_value(sm.current_state()).unwrap()
}

/// A check while hivectl brings the relay back leaves it alone, and the page
/// says that it is starting. Once it runs again, the check reads what it does.
#[tokio::test]
async fn a_relay_that_hivectl_restarts_is_left_to_come_back() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    let mut sm = working(&hive, dir.path()).await;

    restarts(&hive);
    sm.poll_relay().await;
    let shown = state(&sm);
    assert_eq!(shown["relay"]["status"], "starting", "{shown}");
    assert_eq!(shown["mode"], "Idle");
    assert!(shown["task"].is_null(), "a task was shown for a relay that is down");

    // It came back: the next check reads what it does again.
    hive.set_relay_status(works(&hive));
    sm.poll_relay().await;
    let shown = state(&sm);
    assert_eq!(shown["relay"]["status"], "working", "{shown}");
    assert!(!shown["task"].is_null(), "the task the relay came back to was not shown");
}

/// A relay whose supervisor does not bring it back is stopped once the wait
/// for it is over, and the page says that it stopped.
#[tokio::test]
async fn a_relay_that_does_not_come_back_is_stopped_after_the_wait() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    let mut sm = working(&hive, dir.path()).await;

    restarts(&hive);
    sm.poll_relay().await;
    assert_eq!(state(&sm)["relay"]["status"], "starting");

    hive.wait(RESTART_LIMIT);
    sm.poll_relay().await;
    let shown = state(&sm);
    assert_eq!(shown["relay"]["status"], "stopped", "{shown}");
    assert_eq!(shown["mode"], "NeedsAttention");
    assert_eq!(
        shown["reason"]["RelayStopped"]["action"], "Click Start to run it again",
        "{shown}"
    );
}
