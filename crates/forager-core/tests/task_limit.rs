//! Lending an AI tool that does not say how much is left: Forager counts the
//! relay's new tasks in place of a reserve. The tests talk to the service the
//! way the window does, in JSON. Pi is the first tool of this kind.

use forager_core::hive::fake::FakeHiveClient;
use forager_core::hive::{Hive, HiveError};
use forager_core::join::CONSENT_STATEMENT_NUMBER;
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

fn set_limit(tool: &str, limit: u32) -> Value {
    json!({"type": "SetTaskLimit", "tool": tool, "limit": limit})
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
    send(&mut sm, json!({"type": "GiveConsent", "statement": CONSENT_STATEMENT_NUMBER})).await;
    relay_says(hive, "ready", Value::Null);
    let (_, refused) = send(&mut sm, json!({"type": "Start"})).await;
    assert_eq!(refused, None);
    sm
}

/// Three new tasks unless another limit is chosen, which is kept for that tool
/// alone. A tool with a usage reading has none.
#[tokio::test]
async fn a_tool_without_a_reading_has_a_limit_of_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    let mut sm = service(&hive, dir.path()).await;
    let (state, refused) = send(&mut sm, set_tool("pi")).await;
    assert_eq!((&state["task_limit"], refused), (&json!(3), None));
    let written = std::fs::read_to_string(dir.path().join("settings.json")).unwrap();
    assert!(!written.contains("task_limit"), "{written}");

    let (state, refused) = send(&mut sm, set_limit("pi", 10)).await;
    assert_eq!((&state["task_limit"], refused), (&json!(10), None));
    let (state, _) = send(&mut sm, set_tool("claude")).await;
    assert_eq!(state.get("task_limit"), None);
    send(&mut sm, set_tool("pi")).await;

    let mut again = service(&hive, dir.path()).await;
    assert_eq!(shown(&again)["task_limit"], 10);
    // 0 is no limit.
    let (state, refused) = send(&mut again, set_limit("pi", 0)).await;
    assert_eq!((&state["task_limit"], refused), (&json!(0), None));
    for (command, code) in [
        (set_limit("claude", 3), "NO_TASK_LIMIT"),
        (set_limit("agy", 3), "NO_TASK_LIMIT"),
        (set_limit("codex", 3), "NO_TASK_LIMIT"),
        (set_limit("no-such-tool", 3), "UNKNOWN_TOOL"),
        (set_limit("pi", 1001), "INVALID_TASK_LIMIT"),
    ] {
        let (state, refused) = send(&mut again, command).await;
        assert_eq!((&state["task_limit"], refused.as_deref()), (&json!(0), Some(code)));
    }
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

/// A relay that was running already shows the limit it was started with, which
/// need not be the saved one.
#[tokio::test]
async fn a_found_relay_shows_its_own_limit() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    with_a_pi_relay(&hive, dir.path()).await;
    let count = json!({"taken": 1, "limit": 5, "done": false});
    relay_says(&hive, "ready", count.clone());
    let found = adopt_running(hive.as_ref(), 20, None, "pi")
        .unwrap()
        .expect("the running relay is adopted");
    let relay = serde_json::to_value(&found.observation.relay).unwrap();
    assert_eq!(relay["tasks"], count);
}

/// A relay that took its tasks still fixes its own pull requests, and then
/// ends by itself. That is no error, and only a Start gives it more tasks.
#[tokio::test]
async fn a_relay_that_took_its_tasks_ends_without_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    let mut sm = with_a_pi_relay(&hive, dir.path()).await;
    relay_says(&hive, "idle", json!({"taken": 3, "limit": 3, "done": true}));
    sm.poll_relay().await;
    let state = shown(&sm);
    assert_eq!((&state["mode"], &state["reason"]["TasksTaken"]["tasks"]), (&json!("Idle"), &json!(3)));
    let action = state["reason"]["TasksTaken"]["action"].as_str().unwrap();
    assert!(action.contains("its own pull requests"), "{action}");

    // hivectl says nothing of the count once the relay has ended.
    relay_says(&hive, "stopped", Value::Null);
    sm.poll_relay().await;
    let state = shown(&sm);
    assert_eq!((&state["mode"], &state["relay"]["status"]), (&json!("Idle"), &json!("stopped")));
    assert_eq!(state["reason"]["TasksTaken"]["tasks"], 3);
    let action = state["reason"]["TasksTaken"]["action"].as_str().unwrap();
    assert!(action.contains("Start"), "{action}");
    // The next service does not say that lending was interrupted.
    let written = std::fs::read_to_string(dir.path().join("settings.json")).unwrap();
    assert!(!written.contains("lending_for"), "{written}");

    sm.poll_relay().await;
    assert_eq!(hive.relay_start_calls(), 1, "Forager starts no other by itself");
    relay_says(&hive, "ready", json!({"taken": 0, "limit": 3, "done": false}));
    let (state, refused) = send(&mut sm, json!({"type": "Start"})).await;
    assert_eq!((refused, state["reason"].get("TasksTaken")), (None, None));
    assert_eq!(hive.relay_start_calls(), 2);
}

/// hive counts a task late, and the relay may end between two polls once the
/// last one is finished. That end is no error either.
#[tokio::test]
async fn an_end_right_after_the_last_task_is_no_error() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    let mut sm = with_a_pi_relay(&hive, dir.path()).await;
    relay_says(&hive, "working", json!({"taken": 2, "limit": 3, "done": false}));
    let mut working = serde_json::to_value(hive.get_relay_status()).unwrap();
    working["current_task"] = json!({
        "repository": "example/repo", "issue_or_pr": "7", "started_at": "2026-12-26T10:00:00Z",
    });
    hive.set_relay_status(serde_json::from_value(working.clone()).unwrap());
    sm.poll_relay().await;
    assert_eq!(shown(&sm)["mode"], "Working");
    working["current_task"] = Value::Null;
    hive.set_relay_status(serde_json::from_value(working).unwrap());
    relay_says(&hive, "stopped", Value::Null);
    sm.poll_relay().await;
    let state = shown(&sm);
    assert_eq!((&state["mode"], &state["reason"]["TasksTaken"]["tasks"]), (&json!("Idle"), &json!(3)));
}

/// One that ends before that still asks for attention.
#[tokio::test]
async fn a_relay_that_ends_before_its_limit_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    let mut sm = with_a_pi_relay(&hive, dir.path()).await;
    relay_says(&hive, "idle", json!({"taken": 2, "limit": 3, "done": false}));
    sm.poll_relay().await;
    relay_says(&hive, "stopped", Value::Null);
    sm.poll_relay().await;
    let state = shown(&sm);
    assert_eq!(state["mode"], "NeedsAttention");
    assert!(state["reason"]["RelayStopped"].is_object(), "{}", state["reason"]);
}

/// The same status with a task that runs since `started_at`.
fn relay_works(hive: &FakeHiveClient, started_at: &str, tasks: Value) {
    relay_says(hive, "working", tasks);
    let mut working = serde_json::to_value(hive.get_relay_status()).unwrap();
    working["current_task"] = json!({
        "repository": "example/repo", "issue_or_pr": "7", "started_at": started_at,
    });
    hive.set_relay_status(serde_json::from_value(working).unwrap());
}

/// The relay has ended, and hivectl says nothing of its task or count.
fn relay_ends(hive: &FakeHiveClient) {
    let mut ended = serde_json::to_value(hive.get_relay_status()).unwrap();
    ended["current_task"] = Value::Null;
    hive.set_relay_status(serde_json::from_value(ended).unwrap());
    relay_says(hive, "stopped", Value::Null);
}

/// The count may rise while a task runs. It then includes that task, so the
/// second of three is not the last, and an end during it is an error.
#[tokio::test]
async fn an_end_during_the_second_to_last_task_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    let mut sm = with_a_pi_relay(&hive, dir.path()).await;
    for taken in [1, 2, 2] {
        let count = json!({"taken": taken, "limit": 3, "done": false});
        relay_works(&hive, "2026-12-26T10:00:00Z", count);
        sm.poll_relay().await;
    }
    relay_ends(&hive);
    sm.poll_relay().await;
    let state = shown(&sm);
    assert_eq!(state["mode"], "NeedsAttention");
    assert!(state["reason"]["RelayStopped"].is_object(), "{}", state["reason"]);
}

/// The last task is still told when it follows the one before it between two
/// polls, with the same count.
#[tokio::test]
async fn the_last_task_right_after_another_is_told() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    let mut sm = with_a_pi_relay(&hive, dir.path()).await;
    for (started_at, taken) in
        [("2026-12-26T10:00:00Z", 1), ("2026-12-26T10:00:00Z", 2), ("2026-12-26T11:00:00Z", 2)]
    {
        relay_works(&hive, started_at, json!({"taken": taken, "limit": 3, "done": false}));
        sm.poll_relay().await;
    }
    relay_ends(&hive);
    sm.poll_relay().await;
    let state = shown(&sm);
    assert_eq!(
        (&state["mode"], &state["reason"]["TasksTaken"]["tasks"]),
        (&json!("Idle"), &json!(3))
    );
}

/// The largest count hivectl can report does not overflow.
#[tokio::test]
async fn the_largest_count_does_not_overflow() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    let mut sm = with_a_pi_relay(&hive, dir.path()).await;
    let count = json!({"taken": u32::MAX, "limit": u32::MAX, "done": false});
    relay_works(&hive, "2026-12-26T10:00:00Z", count);
    sm.poll_relay().await;
    assert_eq!(shown(&sm)["mode"], "Working");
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
