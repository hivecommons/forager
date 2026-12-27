//! A relay that could not be stopped may still take work. The warning about it
//! stays until the relay stops, or until it is paused and resumed. The tests
//! talk to the service the way the window does, in JSON.

use forager_core::hive::fake::FakeHiveClient;
use forager_core::hive::{Hive, HiveError};
use forager_core::join::CONSENT_STATEMENT_NUMBER;
use forager_core::protocol::{AuthToken, Command, Event};
use forager_core::reason::Reason;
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

/// A service whose relays `bees` and `bees-review` run and cannot be stopped.
async fn with_two_relays(hive: &Arc<FakeHiveClient>, dir: &Path) -> ServiceStateMachine {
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
        json!({"type": "AddRelay", "name": "bees-review", "model": "claude-opus-5-5", "effort": "high"}),
        json!({"type": "Start", "relay": "bees-review"}),
    ] {
        assert_eq!(send(&mut sm, command.clone()).await, None, "{command}");
    }
    hive.set_named_relay_status("bees-review", hive.get_relay_status());
    hive.set_fail("relay_stop", HiveError::Other("hivectl refused".into()));
    sm
}

/// Both relays work on a task from now on.
fn give_tasks(hive: &FakeHiveClient) {
    let mut now = serde_json::to_value(hive.get_relay_status()).unwrap();
    now["status"] = json!("working");
    now["current_task"] = json!({
        "repository": "example/repo", "issue_or_pr": "7", "started_at": "2026-12-26T10:00:00Z",
    });
    let now: forager_core::hive::RelayStatus = serde_json::from_value(now).unwrap();
    hive.set_relay_status(now.clone());
    hive.set_named_relay_status("bees-review", now);
}

/// The mode and the action of the warning, if it is shown: of the hive's own
/// relay, then of the named one.
fn shown(sm: &ServiceStateMachine) -> [(String, Option<String>); 2] {
    let state = serde_json::to_value(sm.current_state()).unwrap();
    let named = state["relays"].as_array().and_then(|relays| {
        relays.iter().find(|relay| relay["name"] == "bees-review")
    });
    [&state, named.unwrap_or(&Value::Null)].map(|of| {
        let action = of["reason"]["RelayStopFailed"]["action"].as_str();
        (of["mode"].as_str().unwrap_or("none").to_string(), action.map(str::to_string))
    })
}

fn warned() -> [(String, Option<String>); 2] {
    ["Choose Stop contributing to try again", "Choose Stop to try again"]
        .map(|action| ("NeedsAttention".to_string(), Some(action.to_string())))
}

#[tokio::test]
async fn the_warning_stays_until_the_relay_stops() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    let mut sm = with_two_relays(&hive, dir.path()).await;
    let stop = json!({"type": "Quit", "finish_first": false});
    assert_eq!(send(&mut sm, stop.clone()).await.as_deref(), Some("RELAY_STOP_FAILED"));
    assert_eq!(shown(&sm), warned());
    for _ in 0..2 {
        sm.poll_relay().await;
        assert_eq!(shown(&sm), warned(), "after a check on the relays");
    }

    // A status that cannot be read for a while does not end it either.
    hive.set_fail("relay_status", HiveError::Other("no answer".into()));
    for _ in 0..5 {
        sm.poll_relay().await;
    }
    hive.clear_fail("relay_status");
    sm.poll_relay().await;
    assert_eq!(shown(&sm), warned(), "after a status that could not be read");

    hive.clear_fail("relay_stop");
    assert_eq!(send(&mut sm, stop).await, None);
    assert_eq!(hive.get_relay_status().status, "stopped");
    assert_eq!(shown(&sm)[0], ("Idle".to_string(), None));
}

/// A check that tries to stop the relays itself, and cannot either, does not
/// replace the warning, and the task under it still holds back another hive.
#[tokio::test]
async fn another_stop_that_fails_keeps_the_warning() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    let mut sm = with_two_relays(&hive, dir.path()).await;
    give_tasks(&hive);
    sm.poll_relay().await;
    send(&mut sm, json!({"type": "Quit", "finish_first": false})).await;
    assert_eq!(shown(&sm), warned());

    // hivectl does not see the relays for a moment, so the check stops them.
    let running = hive.get_relay_status();
    let mut ended = running.clone();
    ended.status = "stopped".to_string();
    hive.set_relay_status(ended.clone());
    hive.set_named_relay_status("bees-review", ended.clone());
    sm.poll_relay().await;
    assert_eq!(shown(&sm), warned(), "after a check that could not stop them");
    assert!(sm.join_refusal("other-hive").is_some());

    hive.set_relay_status(running.clone());
    hive.set_named_relay_status("bees-review", running);
    sm.poll_relay().await;
    assert_eq!(shown(&sm), warned(), "after the relays are seen again");

    // Once such a stop goes through, the warning is over.
    hive.clear_fail("relay_stop");
    hive.set_relay_status(ended.clone());
    hive.set_named_relay_status("bees-review", ended);
    sm.poll_relay().await;
    assert_eq!(shown(&sm)[0], ("NeedsAttention".to_string(), None));
    assert_eq!(shown(&sm)[1].1, None);
}

#[tokio::test]
async fn pause_and_resume_end_the_warning() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    let mut sm = with_two_relays(&hive, dir.path()).await;
    send(&mut sm, json!({"type": "Quit", "finish_first": false})).await;
    sm.poll_relay().await;
    assert_eq!(shown(&sm), warned());
    for relay in [json!({}), json!({"relay": "bees-review"})] {
        for name in ["Pause", "Resume"] {
            let mut command = relay.clone();
            command["type"] = json!(name);
            assert_eq!(send(&mut sm, command).await, None, "{name}");
        }
    }
    sm.poll_relay().await;
    let idle = ("Idle".to_string(), None);
    assert_eq!(shown(&sm), [idle.clone(), idle]);
}

/// The task still runs under the warning, so a stop that lets it finish waits
/// for it, and another hive cannot be chosen.
#[tokio::test]
async fn a_task_under_the_warning_can_still_finish() {
    for named in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let hive = Arc::new(FakeHiveClient::new());
        let mut sm = with_two_relays(&hive, dir.path()).await;
        let idle = hive.get_relay_status();
        give_tasks(&hive);
        sm.poll_relay().await;
        send(&mut sm, json!({"type": "Quit", "finish_first": false})).await;
        give_tasks(&hive);
        sm.poll_relay().await;
        assert_eq!(shown(&sm), warned());

        assert!(sm.join_refusal("other-hive").is_some());

        // Nor while the relay takes no new tasks: this one still runs. With
        // only the hive's own relay busy, nothing else refuses.
        hive.set_named_relay_status("bees-review", idle.clone());
        sm.poll_relay().await;
        assert_eq!(send(&mut sm, json!({"type": "NoNewTasks"})).await, None);
        assert!(sm.join_refusal("other-hive").is_some(), "with no new tasks");
        assert_eq!(send(&mut sm, json!({"type": "AllowNewTasks"})).await, None);
        give_tasks(&hive);
        sm.poll_relay().await;
        assert_eq!(shown(&sm), warned(), "after no new tasks");

        hive.clear_fail("relay_stop");
        let mut stop = json!({"type": "Quit", "finish_first": true});
        if named {
            stop["relay"] = json!("bees-review");
        }
        assert_eq!(send(&mut sm, stop).await, None);
        for name in ["bees", "bees-review"] {
            let now = hive.relay_status(name).unwrap();
            assert!(now.status != "stopped" && now.current_task.is_some(), "{name}: {now:?}");
        }
        let [own, review] = shown(&sm);
        assert_eq!(review, ("Draining".to_string(), None));
        assert_eq!(own.0, if named { "NeedsAttention" } else { "Draining" });
    }
}

#[test]
fn the_warning_has_a_stable_code_and_the_words_of_the_error() {
    let reason = json!({"RelayStopFailed": {"action": "Choose Stop to try again"}});
    let reason: Reason = serde_json::from_value(reason).unwrap();
    assert_eq!(reason.code(), "RELAY_STOP_FAILED");
    assert_eq!(reason.text(), "The relay could not be stopped; it may still take work");
    assert_eq!(reason.action(), Some("Choose Stop to try again"));
}
