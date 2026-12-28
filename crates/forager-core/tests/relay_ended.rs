//! A named relay that ends by itself stays in the state with the reason, until
//! it is started or removed, or the contributor dismisses it.

use forager_core::hive::fake::FakeHiveClient;
use forager_core::hive::{Hive, RelayModel};
use forager_core::join::CONSENT_STATEMENT_NUMBER;
use forager_core::protocol::{AuthToken, Command};
use forager_core::service::ServiceCommand;
use forager_core::service::state_machine::ServiceStateMachine;
use forager_core::status::{StatusKind, surface};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use tokio::sync::broadcast;

async fn send(sm: &mut ServiceStateMachine, command: Value) {
    let command: Command = serde_json::from_value(command).expect("a command of the protocol");
    sm.handle_command(ServiceCommand::from(command)).await.unwrap();
}

/// The hive `bees` with its added relay `docs`, which runs.
async fn docs_runs(dir: &Path) -> (Arc<FakeHiveClient>, ServiceStateMachine) {
    let hive = Arc::new(FakeHiveClient::new());
    hive.add_joined_externally("bees", "https://hub.example.com");
    hive.set_active_profile("bees");
    let model = RelayModel { model: "claude-opus-5-5", effort: "high" };
    hive.hive_add_relay("bees", "docs", "claude", model).unwrap();
    let mut sm = ServiceStateMachine::new(AuthToken::new(), broadcast::channel(16).0)
        .with_hive(hive.clone())
        .with_settings_file(dir.join("settings.json"));
    let checks = json!({
        "container_runtime": "Ok", "hivectl": "Ok", "github_signin": "Ok", "claude_signin": "Ok",
    });
    send(&mut sm, json!({"type": "UpdateSetup", "checks": checks})).await;
    let join = json!({"type": "JoinHive", "hub": "https://hub.example.com", "hive": "bees"});
    send(&mut sm, join).await;
    send(&mut sm, json!({"type": "GiveConsent", "statement": CONSENT_STATEMENT_NUMBER})).await;
    docs_starts(&hive, &mut sm).await;
    (hive, sm)
}

async fn docs_starts(hive: &FakeHiveClient, sm: &mut ServiceStateMachine) {
    docs_is(hive, "ready");
    send(sm, json!({"type": "Start", "relay": "docs"})).await;
    assert_eq!(names(sm, "relays"), ["docs"]);
}

/// What hivectl says of the relay `docs` from now on.
fn docs_is(hive: &FakeHiveClient, says: &str) {
    let mut status = serde_json::to_value(hive.get_relay_status()).unwrap();
    status["status"] = json!(says);
    hive.set_named_relay_status("docs", serde_json::from_value(status).unwrap());
}

/// The names in the list `list` of the state.
fn names(sm: &ServiceStateMachine, list: &str) -> Vec<String> {
    let state = serde_json::to_value(sm.current_state()).unwrap();
    let rows = state[list].as_array().cloned().unwrap_or_default();
    rows.iter().map(|row| row["name"].as_str().unwrap().to_string()).collect()
}

/// The relay `docs` is stopped in a terminal, and Forager sees it.
async fn docs_ends(hive: &FakeHiveClient, sm: &mut ServiceStateMachine) {
    docs_is(hive, "stopped");
    sm.poll_relay().await;
    assert_eq!(names(sm, "relays"), Vec::<String>::new());
}

#[tokio::test]
async fn a_relay_that_ended_by_itself_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let (hive, mut sm) = docs_runs(dir.path()).await;
    docs_ends(&hive, &mut sm).await;
    let state = serde_json::to_value(sm.current_state()).unwrap();
    assert_eq!(state["ended"][0]["name"], "docs");
    assert_eq!(state["ended"][0]["mode"], "NeedsAttention");
    assert!(state["ended"][0]["reason"]["RelayStopped"].is_object(), "{state}");
    let shown = surface(&sm.current_state());
    assert_eq!(shown.kind, StatusKind::NeedsAttention);
    assert_eq!(shown.title, "Forager — docs needs attention");
}

#[tokio::test]
async fn a_start_or_dismiss_takes_it_off_the_list() {
    let dir = tempfile::tempdir().unwrap();
    let (hive, mut sm) = docs_runs(dir.path()).await;
    docs_ends(&hive, &mut sm).await;
    assert_eq!(names(&sm, "ended"), ["docs"]);
    docs_starts(&hive, &mut sm).await;
    assert_eq!(names(&sm, "ended"), Vec::<String>::new());

    docs_ends(&hive, &mut sm).await;
    send(&mut sm, json!({"type": "Dismiss", "relay": "Docs"})).await;
    assert_eq!(names(&sm, "ended"), Vec::<String>::new());
}

#[tokio::test]
async fn a_relay_that_was_asked_to_stop_is_not_listed() {
    let dir = tempfile::tempdir().unwrap();
    let (hive, mut sm) = docs_runs(dir.path()).await;
    send(&mut sm, json!({"type": "Quit", "relay": "docs", "finish_first": false})).await;
    assert_eq!((names(&sm, "relays"), names(&sm, "ended")), (vec![], vec![]));
    docs_starts(&hive, &mut sm).await;
    docs_ends(&hive, &mut sm).await;
    assert_eq!(names(&sm, "ended"), ["docs"]);
    send(&mut sm, json!({"type": "RemoveRelay", "name": "docs"})).await;
    assert_eq!(names(&sm, "ended"), Vec::<String>::new());
}

#[tokio::test]
async fn one_that_took_all_its_new_tasks_is_not_listed() {
    let dir = tempfile::tempdir().unwrap();
    let (hive, mut sm) = docs_runs(dir.path()).await;
    let mut status = serde_json::to_value(hive.get_relay_status()).unwrap();
    status["status"] = json!("ready");
    status["tasks"] = json!({"taken": 3, "limit": 3, "done": true});
    hive.set_named_relay_status("docs", serde_json::from_value(status).unwrap());
    sm.poll_relay().await;
    docs_ends(&hive, &mut sm).await;
    assert_eq!(names(&sm, "ended"), Vec::<String>::new());
}

#[tokio::test]
async fn another_hive_takes_the_list_away() {
    let dir = tempfile::tempdir().unwrap();
    let (hive, mut sm) = docs_runs(dir.path()).await;
    docs_ends(&hive, &mut sm).await;
    assert_eq!(names(&sm, "ended"), ["docs"]);
    let join = json!({"type": "JoinHive", "hub": "https://hub.example.com", "hive": "wasps"});
    send(&mut sm, join).await;
    assert_eq!(sm.current_state().hive.as_ref().unwrap().hive_name, "wasps");
    assert_eq!(names(&sm, "ended"), Vec::<String>::new());
}
