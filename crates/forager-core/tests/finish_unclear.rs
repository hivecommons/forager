//! "Finish the current task, then stop" waits for the task also when nobody can
//! say for a while what the relay does.

use forager_core::hive::fake::FakeHiveClient;
use forager_core::hive::{Hive, HiveError, RelayStatus};
use forager_core::join::CONSENT_STATEMENT_NUMBER;
use forager_core::protocol::{AuthToken, Command, Event};
use forager_core::service::ServiceCommand;
use forager_core::service::state_machine::ServiceStateMachine;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use tokio::sync::broadcast;

/// The hive's own relay, and one from Your relays.
const BOTH: [&str; 2] = ["bees", "docs"];

/// Send `command` as the window writes it.
async fn send(sm: &mut ServiceStateMachine, command: Value) {
    let shown = command.to_string();
    let command: Command = serde_json::from_value(command).unwrap();
    for event in sm.handle_command(ServiceCommand::from(command)).await.unwrap() {
        assert!(!matches!(event, Event::Error { .. }), "{shown}: {event:?}");
    }
}

/// A service whose relays `bees` and `docs` each work on a task.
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
        json!({"type": "AddRelay", "name": "docs", "model": "claude-opus-5-5", "effort": "high"}),
        json!({"type": "Start", "relay": "docs"}),
    ] {
        send(&mut sm, command).await;
    }
    both_say(hive, &works(hive));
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

fn both_say(hive: &FakeHiveClient, status: &RelayStatus) {
    hive.set_relay_status(status.clone());
    hive.set_named_relay_status("docs", status.clone());
}

/// Whether the window shows a task for the relay.
fn has_task(sm: &ServiceStateMachine, relay: &str) -> bool {
    let state = serde_json::to_value(sm.current_state()).unwrap();
    if relay == "bees" {
        return !state["task"].is_null();
    }
    let rows = state["relays"].as_array().cloned().unwrap_or_default();
    rows.iter().any(|row| row["name"] == relay && !row["task"].is_null())
}

/// Which of the relays run, and have their task shown.
fn at_work(sm: &ServiceStateMachine, hive: &FakeHiveClient) -> Vec<&'static str> {
    let runs = |relay: &str| hive.relay_status(relay).unwrap().status != "stopped";
    BOTH.into_iter().filter(|relay| runs(relay) && has_task(sm, relay)).collect()
}

fn finish_first() -> Value {
    json!({"type": "Quit", "finish_first": true})
}

/// The tasks end, and the next check stops the relays.
async fn then_they_stop(sm: &mut ServiceStateMachine, hive: &FakeHiveClient, before: &RelayStatus) {
    let mut done = before.clone();
    done.status = "idle".into();
    done.current_task = None;
    both_say(hive, &done);
    sm.poll_relay().await;
    for relay in BOTH {
        assert_eq!(hive.relay_status(relay).unwrap().status, "stopped", "{relay}");
    }
}

#[tokio::test]
async fn it_waits_when_the_status_cannot_be_read() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    let mut sm = working(&hive, dir.path()).await;
    let works = works(&hive);
    hive.set_fail("relay_status", HiveError::Other("no answer".into()));
    for _ in 0..5 {
        sm.poll_relay().await;
    }
    let state = serde_json::to_value(sm.current_state()).unwrap();
    assert_eq!(state["mode"], "NeedsAttention");

    send(&mut sm, finish_first()).await;
    sm.poll_relay().await;
    hive.clear_fail("relay_status");
    assert_eq!(at_work(&sm, &hive), BOTH, "the task was cut off");
    then_they_stop(&mut sm, &hive, &works).await;
}

/// hivectl's supervisor of the relay is gone. The relay works on, and hivectl
/// still says on what.
#[tokio::test]
async fn it_waits_when_the_supervisor_is_gone() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    let mut sm = working(&hive, dir.path()).await;
    let works = works(&hive);
    let mut dead = works.clone();
    dead.status = "error".into();
    dead.idle_reason = Some("supervisor_dead".into());
    both_say(&hive, &dead);
    sm.poll_relay().await;

    send(&mut sm, finish_first()).await;
    assert_eq!(at_work(&sm, &hive), BOTH, "the task was cut off");
    then_they_stop(&mut sm, &hive, &works).await;
}

/// hivectl answers, but could not read what the relay does. Then its answer has
/// neither task nor quota, and in the last case no container either. Asking the
/// relay to take no new tasks fails for the same reason the status could not
/// be read, as it does with the real hivectl.
#[tokio::test]
async fn an_answer_that_knows_nothing_does_not_end_the_task() {
    let reasons = ["status_unavailable", "status_unreadable", "status_stale", "pid_record_unreadable"];
    let mut cut_off = Vec::new();
    for reason in reasons {
        for asked in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let hive = Arc::new(FakeHiveClient::new());
            let mut sm = working(&hive, dir.path()).await;
            let works = works(&hive);
            if asked {
                send(&mut sm, finish_first()).await;
            }
            let mut unknown = works.clone();
            unknown.status = "error".into();
            unknown.idle_reason = Some(reason.into());
            unknown.current_task = None;
            unknown.quota = None;
            if reason == "pid_record_unreadable" {
                unknown.isolation = None;
            }
            both_say(&hive, &unknown);
            hive.set_fail("relay_drain", HiveError::Other("no answer".into()));
            sm.poll_relay().await;
            hive.clear_fail("relay_drain");
            if at_work(&sm, &hive) != BOTH {
                cut_off.push((reason, asked));
                continue;
            }
            both_say(&hive, &works);
            sm.poll_relay().await;
            assert_eq!(at_work(&sm, &hive), BOTH, "{reason}, asked to stop: {asked}");
            if asked {
                then_they_stop(&mut sm, &hive, &works).await;
            }
        }
    }
    assert_eq!(cut_off, [], "the task is gone after this answer (reason, asked to stop)");
}

/// "Finish the current task, then stop" is over once the relay ends, also when
/// it ends before the next check — stopped in a terminal, say — and not only
/// for a relay that was added: neither kind shows a fault or sends a
/// notification.
#[tokio::test]
async fn a_relay_that_ends_before_the_stop_is_no_fault() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    let mut sm = working(&hive, dir.path()).await;
    let works = works(&hive);

    send(&mut sm, finish_first()).await;
    let mut ended = works.clone();
    ended.status = "stopped".into();
    ended.current_task = None;
    both_say(&hive, &ended);
    sm.poll_relay().await;

    let state = serde_json::to_value(sm.current_state()).unwrap();
    assert_eq!(state["mode"], "Idle", "{state}");
    assert!(state["reason"]["NoWork"].is_object(), "{state}");
    assert!(state["task"].is_null(), "{state}");
    assert_eq!(state["relay"]["status"], "stopped", "{state}");
    // The relay that was added ends quietly, as it did before.
    let rows = state["relays"].as_array().cloned().unwrap_or_default();
    assert!(rows.iter().all(|row| row["name"] != "docs"), "{state}");
}
