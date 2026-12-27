//! What the contributor chooses while copies of a relay start or run holds for
//! the copies too, and the state says when one of them is missing.

use forager_core::hive::fake::FakeHiveClient;
use forager_core::hive::{Hive, RelayStatus, RelayTask};
use forager_core::join::CONSENT_STATEMENT_NUMBER;
use forager_core::protocol::{AuthToken, Command};
use forager_core::service::socket::SocketConfig;
use forager_core::service::state_machine::{ServiceStateMachine, StartPlan};
use forager_core::service::{ForagerService, ServiceCommand, ServiceOptions};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::broadcast;
use tokio::time::Duration;

fn command(command: Value) -> ServiceCommand {
    ServiceCommand::from(serde_json::from_value::<Command>(command).unwrap())
}

fn copies(copies: u32) -> ServiceCommand {
    command(json!({"type": "EditRelay", "name": "bees", "copies": copies}))
}

fn checks() -> ServiceCommand {
    command(json!({"type": "UpdateSetup", "checks": {
        "container_runtime": "Ok", "hivectl": "Ok", "github_signin": "Ok", "claude_signin": "Ok",
    }}))
}

fn with_task(mut status: RelayStatus) -> RelayStatus {
    status.status = "working".into();
    status.current_task = Some(RelayTask {
        repository: "example/repo".into(),
        issue_or_pr: "#1".into(),
        started_at: "2026-12-24T10:00:00Z".into(),
        hold_deadline: None,
    });
    status
}

/// hivectl with the hive `bees`, whose own relay has a task. Each relay has a
/// status of its own.
fn hivectl() -> Arc<FakeHiveClient> {
    let hive = FakeHiveClient::new();
    hive.add_joined_externally("bees", "https://hub.example.com");
    hive.set_active_profile("bees");
    let idle = hive.get_relay_status();
    hive.set_named_relay_status("bees", with_task(idle.clone()));
    for number in 2..=12 {
        hive.set_named_relay_status(&format!("bees.{number}"), idle.clone());
    }
    Arc::new(hive)
}

/// A service whose relay `bees` runs, and which has just begun to start two
/// copies of it: hivectl takes a moment to say how much memory is free.
async fn starts_copies(hive: &Arc<FakeHiveClient>, dir: &Path) -> ForagerService {
    let settings = dir.join("settings.json");
    let saved = json!({
        "start_at_login": false, "quota_reserve_percent": 20,
        "consent": {"statement": CONSENT_STATEMENT_NUMBER, "given_at": 1_798_000_000},
    });
    std::fs::write(&settings, saved.to_string()).unwrap();
    let options = ServiceOptions { hive: Some(hive.clone()), settings_file: Some(settings) };
    let socket = tempfile::tempdir().unwrap().keep();
    let config = SocketConfig::in_dir(&socket, AuthToken::new());
    let service = ForagerService::start_with(config, options).await.unwrap();
    for each in [checks(), command(json!({"type": "Start"}))] {
        service.send_command(each).await.unwrap();
    }
    hive.set_delay("free_memory_gb", Duration::from_millis(500));
    service.send_command(copies(3)).await.unwrap();
    service
}

/// The names of the relays that run a while later, and the state then.
async fn later(service: &ForagerService) -> (Vec<String>, Value) {
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let state = service.get_state().await;
    let names = state.relays.iter().map(|row| row.name.clone()).collect();
    (names, serde_json::to_value(state).unwrap())
}

#[tokio::test]
async fn a_quit_after_the_task_is_kept_while_copies_start() {
    let (hive, dir) = (hivectl(), tempfile::tempdir().unwrap());
    let service = starts_copies(&hive, dir.path()).await;
    service.send_command(command(json!({"type": "Exit", "finish_first": true}))).await.unwrap();
    let (names, state) = later(&service).await;
    assert_eq!(state["after_task"], "Quit");
    assert_eq!(names, ["bees"]);
    assert_eq!(state.get("copies_short"), None);
}

#[tokio::test]
async fn a_smaller_number_counts_for_the_copy_that_is_next() {
    let (hive, dir) = (hivectl(), tempfile::tempdir().unwrap());
    let service = starts_copies(&hive, dir.path()).await;
    service.send_command(copies(1)).await.unwrap();
    let (names, state) = later(&service).await;
    assert_eq!(names, ["bees"]);
    assert_eq!(state.get("copies_short"), None);
}

#[tokio::test]
async fn no_copy_is_missing_once_its_relay_stops() {
    let (hive, dir) = (hivectl(), tempfile::tempdir().unwrap());
    let service = starts_copies(&hive, dir.path()).await;
    let stop = json!({"type": "Quit", "relay": "bees", "finish_first": true});
    service.send_command(command(stop)).await.unwrap();
    let (names, state) = later(&service).await;
    assert_eq!(names, ["bees"]);
    assert_eq!(state["relays"][0]["mode"], "Draining");
    assert_eq!(state.get("copies_short"), None);
}

/// The state machine with `bees` and all its copies running, `count` in all.
async fn machine(hive: &Arc<FakeHiveClient>, dir: &Path, count: u32) -> ServiceStateMachine {
    let mut sm = ServiceStateMachine::new(AuthToken::new(), broadcast::channel(16).0)
        .with_hive(hive.clone())
        .with_settings_file(dir.join("settings.json"));
    let join = json!({"type": "JoinHive", "hub": "https://hub.example.com", "hive": "bees"});
    let agree = json!({"type": "GiveConsent", "statement": CONSENT_STATEMENT_NUMBER});
    let start = json!({"type": "Start"});
    for each in [checks(), command(join), command(agree), copies(count), command(start)] {
        sm.handle_command(each).await.unwrap();
    }
    for number in 2..=count {
        let start = json!({"type": "Start", "relay": format!("bees.{number}")});
        sm.handle_command(command(start)).await.unwrap();
    }
    assert_eq!(sm.current_state().relays.len(), count as usize);
    sm
}

#[tokio::test]
async fn a_copy_starts_also_while_the_relays_are_checked() {
    let (hive, dir) = (hivectl(), tempfile::tempdir().unwrap());
    let mut sm = machine(&hive, dir.path(), 1).await;
    sm.handle_command(copies(2)).await.unwrap();
    let check = sm.begin_poll().unwrap();
    let plan = sm.begin_start_named("bees.2").await;
    assert!(matches!(plan, StartPlan::Relay { .. }), "the copy is refused");
    drop(check);
}

#[tokio::test]
async fn keep_contributing_leaves_the_number_of_copies_as_chosen() {
    let (hive, dir) = (hivectl(), tempfile::tempdir().unwrap());
    let mut sm = machine(&hive, dir.path(), 3).await;
    for name in ["bees.2", "bees.3"] {
        hive.set_named_relay_status(name, with_task(hive.relay_status(name).unwrap()));
    }
    sm.poll_relay().await;
    sm.handle_command(copies(2)).await.unwrap();
    let stop = json!({"type": "Quit", "relay": "bees.2", "finish_first": true});
    sm.handle_command(command(stop)).await.unwrap();
    sm.handle_command(command(json!({"type": "KeepContributing"}))).await.unwrap();
    let state = serde_json::to_value(sm.current_state()).unwrap();
    // The second goes on. The third is one too many and still stops.
    assert_eq!(state["relays"][1]["after_task"], Value::Null);
    assert_eq!(state["relays"][2]["after_task"], "Stop");
}

#[tokio::test]
async fn a_copy_that_ended_by_itself_is_missed_and_one_that_was_stopped_is_not() {
    let (hive, dir) = (hivectl(), tempfile::tempdir().unwrap());
    let mut sm = machine(&hive, dir.path(), 3).await;
    let ended = |name: &str| {
        let mut status = hive.relay_status(name).unwrap();
        status.status = "stopped".into();
        status.isolation = None;
        status.current_task = None;
        hive.set_named_relay_status(name, status);
    };
    hive.set_named_relay_status("bees.3", with_task(hive.relay_status("bees.3").unwrap()));
    sm.poll_relay().await;
    let stop = json!({"type": "Quit", "relay": "bees.3", "finish_first": true});
    sm.handle_command(command(stop)).await.unwrap();
    ended("bees.3");
    sm.poll_relay().await;
    assert_eq!(sm.current_state().relays.len(), 2);
    assert!(sm.current_state().copies_short.is_empty());
    ended("bees.2");
    for _ in 0..2 {
        sm.poll_relay().await;
        let state = serde_json::to_value(sm.current_state()).unwrap();
        assert_eq!(state["copies_short"], json!({"bees": "bees 2 stopped: The relay stopped."}));
        assert_eq!(state.get("ended"), None, "a copy is told at its relay only");
    }
}

/// A command waits for the check of all relays, and the window waits 5 s for a
/// command. One after another these take 3 s.
#[tokio::test]
async fn many_copies_are_checked_at_the_same_time() {
    let (hive, dir) = (hivectl(), tempfile::tempdir().unwrap());
    let mut sm = machine(&hive, dir.path(), 12).await;
    hive.set_delay("relay_status", Duration::from_millis(250));
    let begun = Instant::now();
    sm.poll_relay().await;
    let took = begun.elapsed();
    assert_eq!(sm.current_state().relays.len(), 12);
    assert!(took < Duration::from_secs(2), "it took {took:?}");
}
