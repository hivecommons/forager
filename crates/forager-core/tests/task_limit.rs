//! Lending an AI tool that does not say how much is left: Forager counts the
//! relay's new tasks in place of a reserve. The tests talk to the service the
//! way the window does, in JSON. Pi is the first tool of this kind.

use forager_core::hive::fake::FakeHiveClient;
use forager_core::hive::{Hive, HiveError};
use forager_core::protocol::{AuthToken, Command, Event};
use forager_core::service::ServiceCommand;
use forager_core::service::relay::adopt_running;
use forager_core::service::state_machine::ServiceStateMachine;
use forager_core::state::Mode;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use tokio::sync::broadcast;

/// A service that keeps its settings in `dir`, with every setup check passed
/// but Claude Code's sign-in, which the tools here do not need.
async fn service(hive: &Arc<FakeHiveClient>, dir: &Path) -> ServiceStateMachine {
    let (tx, _rx) = broadcast::channel(16);
    let mut sm = ServiceStateMachine::new(AuthToken::new(), tx)
        .with_hive(hive.clone())
        .with_settings_file(dir.join("settings.json"));
    let checks = json!({
        "container_runtime": "Ok", "hivectl": "Ok", "github_signin": "Ok",
        "claude_signin": {"Missing": {"fix": "Sign in."}},
    });
    send(&mut sm, json!({"type": "UpdateSetup", "checks": checks})).await;
    sm
}

/// Send `command` as the window writes it. The answer is the state after it,
/// and the code of the error it was refused with, if it was.
async fn send(sm: &mut ServiceStateMachine, command: Value) -> (Value, Option<String>) {
    let command: Command = serde_json::from_value(command.clone())
        .unwrap_or_else(|e| panic!("the service does not know the command {command}: {e}"));
    let events = sm.handle_command(ServiceCommand::from(command)).await.unwrap();
    let refused = events.into_iter().find_map(|event| match event {
        Event::Error { code, .. } => Some(code),
        _ => None,
    });
    (shown(sm), refused)
}

fn shown(sm: &ServiceStateMachine) -> Value {
    serde_json::to_value(sm.current_state()).unwrap()
}

fn set_tool(tool: &str) -> Value {
    json!({"type": "SetTool", "tool": tool})
}

/// What hivectl says about the relay from now on: `status`, and the count of
/// its new tasks. It has no usage reading.
fn relay_says(hive: &FakeHiveClient, status: &str, tasks: Value) {
    let mut now = serde_json::to_value(hive.get_relay_status()).unwrap();
    now["status"] = json!(status);
    now["quota"] = Value::Null;
    now["tasks"] = tasks;
    hive.set_relay_status(serde_json::from_value(now).unwrap());
}

/// A service whose Pi relay was just started, without a usage reading.
async fn with_a_pi_relay(hive: &Arc<FakeHiveClient>, dir: &Path) -> ServiceStateMachine {
    let mut sm = service(hive, dir).await;
    let join = json!({"type": "JoinHive", "hub": "https://hub.example.com", "hive": "bees"});
    send(&mut sm, join).await;
    let (state, refused) = send(&mut sm, set_tool("pi")).await;
    assert_eq!((&state["tool"], refused), (&json!("pi"), None));
    send(&mut sm, json!({"type": "GiveConsent", "statement": 1})).await;
    relay_says(hive, "ready", Value::Null);
    let (_, refused) = send(&mut sm, json!({"type": "Start"})).await;
    assert_eq!(refused, None);
    sm
}

/// A missing reading does not stop, hold or drain such a relay, not at its
/// start, not at a check and not when a later service takes it over. No usage
/// is shown for it.
#[tokio::test]
async fn a_relay_without_a_reading_is_left_to_work() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    let mut sm = with_a_pi_relay(&hive, dir.path()).await;
    for _ in 0..2 {
        let state = shown(&sm);
        assert_eq!(state["mode"], "Idle");
        assert!(state["reason"]["NoWork"].is_object(), "{}", state["reason"]);
        assert_eq!(state["quota"], Value::Null);
        assert_eq!(hive.get_relay_status().status, "ready");
        sm.poll_relay().await;
    }
    assert_eq!(hive.waited(), std::time::Duration::ZERO, "no wait for a reading");

    let found = adopt_running(hive.as_ref(), 20, None, "pi")
        .unwrap()
        .expect("the running relay is adopted");
    assert_eq!(found.observation.mode, Mode::Idle);
    assert_eq!(hive.get_relay_status().status, "ready");
}

/// The relay taken over need not run the tool that is selected: a reading it
/// does report holds it at the reserve.
#[tokio::test]
async fn an_adopted_relay_with_a_reading_is_drained_at_the_reserve() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    let _sm = with_a_pi_relay(&hive, dir.path()).await;
    let mut status = hive.get_relay_status();
    status.quota = FakeHiveClient::new().get_relay_status().quota;
    status.quota.as_mut().unwrap().left_percent = Some(20);
    hive.set_relay_status(status);

    adopt_running(hive.as_ref(), 20, None, "pi")
        .unwrap()
        .expect("the running relay is adopted");
    assert_eq!(hive.get_relay_status().status, "draining");
}

/// Pi does not start without a model. What hivectl prints then says so only in
/// the terms of its launcher.
#[tokio::test]
async fn a_start_without_the_model_it_needs_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    let mut sm = with_a_pi_relay(&hive, dir.path()).await;
    send(&mut sm, json!({"type": "Quit", "finish_first": false})).await;
    relay_says(&hive, "stopped", Value::Null);
    hive.set_fail(
        "relay_start",
        HiveError::HivectlFailed {
            command: "hivectl relay start".into(),
            code: 1,
            stderr: "Error: start relay bees: the relay supervisor exited before the relay wrote \
                     its first status (exit status 1)\nAGENT_MODEL is required for the Pi backend; use provider/model\n\
                     Error: launch relay bees: pi is not ready: exit status 2\n"
                .into(),
        },
    );
    let (state, _) = send(&mut sm, json!({"type": "Start"})).await;
    assert_eq!(
        state["reason"]["RelayStartFailed"]["action"],
        "Choose a model first: this AI tool does not start without one"
    );
}
