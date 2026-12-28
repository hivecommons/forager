//! After a logout or a restart "Start again" starts a relay with its copies,
//! as any other start of it does.

use forager_core::hive::fake::FakeHiveClient;
use forager_core::hive::{Hive, RelayModel};
use forager_core::join::CONSENT_STATEMENT_NUMBER;
use forager_core::protocol::{AuthToken, Command};
use forager_core::service::socket::SocketConfig;
use forager_core::service::{ForagerService, ServiceCommand, ServiceOptions};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use tokio::time::{Duration, timeout};

const ALL: [&str; 5] = ["bees", "bees.2", "docs", "docs.2", "docs.3"];

/// hivectl with the hive `bees` and its saved relay `docs`.
fn hivectl(dir: &Path) -> Arc<FakeHiveClient> {
    let hive = FakeHiveClient::new();
    hive.add_joined_externally("bees", "https://hub.example.com");
    hive.set_active_profile("bees");
    let model = RelayModel { model: "claude-opus-5-5", effort: "high" };
    hive.hive_add_relay("bees", "docs", "claude", model).unwrap();
    // Each has a status of its own, so one that stops does not change another.
    for name in ALL {
        hive.set_named_relay_status(name, hive.get_relay_status());
    }
    let consent = json!({"statement": CONSENT_STATEMENT_NUMBER, "given_at": 1_798_000_000});
    let saved = json!({"start_at_login": false, "quota_reserve_percent": 20, "consent": consent});
    std::fs::write(dir.join("settings.json"), saved.to_string()).unwrap();
    Arc::new(hive)
}

/// A service with its settings in `dir`, past its search for running relays.
async fn service(hive: &Arc<FakeHiveClient>, dir: &Path) -> ForagerService {
    let options =
        ServiceOptions { hive: Some(hive.clone()), settings_file: Some(dir.join("settings.json")) };
    let socket = tempfile::tempdir().unwrap().keep();
    let config = SocketConfig::in_dir(&socket, AuthToken::new());
    let service = ForagerService::start_with(config, options).await.unwrap();
    let checks = json!({
        "container_runtime": "Ok", "hivectl": "Ok", "github_signin": "Ok", "claude_signin": "Ok",
    });
    send(&service, json!({"type": "UpdateSetup", "checks": checks})).await.unwrap();
    // A command for a relay waits until the search is over.
    let _ = send(&service, json!({"type": "AllowNewTasks"})).await;
    service
}

/// Send `command` as the window writes it. The error is the text it was refused
/// with.
async fn send(service: &ForagerService, command: Value) -> Result<(), String> {
    let command: Command = serde_json::from_value(command).expect("the service knows the command");
    service.send_command(ServiceCommand::from(command)).await.map(drop).map_err(|e| e.to_string())
}

fn copies(name: &str, copies: u32) -> Value {
    json!({"type": "EditRelay", "name": name, "copies": copies})
}

async fn state(service: &ForagerService) -> Value {
    serde_json::to_value(service.get_state().await).unwrap()
}

/// Wait until exactly the relays `names` run, and stay so.
async fn runs(service: &ForagerService, names: &[&str]) {
    let running = || async {
        let relays = service.get_state().await.relays;
        let mut now: Vec<String> = relays.into_iter().map(|row| row.name).collect();
        now.sort();
        now
    };
    let mut same = 0;
    let waited = timeout(Duration::from_secs(10), async {
        while same < 20 {
            same = if running().await == names { same + 1 } else { 0 };
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    });
    if waited.await.is_err() {
        panic!("running: {:?}, wanted: {names:?}", running().await);
    }
}

/// A service with two copies of `bees` and three of `docs`, which all run.
async fn all_run(hive: &Arc<FakeHiveClient>, dir: &Path) -> ForagerService {
    let service = service(hive, dir).await;
    send(&service, copies("bees", 2)).await.unwrap();
    send(&service, copies("docs", 3)).await.unwrap();
    send(&service, json!({"type": "Start"})).await.unwrap();
    runs(&service, &ALL[..2]).await;
    send(&service, json!({"type": "Start", "relay": "docs"})).await.unwrap();
    runs(&service, &ALL).await;
    service
}

/// The service that starts after a restart of the computer.
async fn after_a_restart(hive: &Arc<FakeHiveClient>, dir: &Path) -> ForagerService {
    all_run(hive, dir).await.shutdown_gracefully().await.unwrap();
    service(hive, dir).await
}

async fn offer(service: &ForagerService) -> String {
    let state = state(service).await;
    let action = &state["reason"]["LendingPausedAfterRestart"]["action"];
    action.as_str().unwrap_or_default().to_string()
}

async fn resume(service: &ForagerService) -> Result<(), String> {
    send(service, json!({"type": "ResumeLending"})).await
}

#[tokio::test]
async fn each_relay_and_each_copy_starts_once_and_is_named() {
    let dir = tempfile::tempdir().unwrap();
    let hive = hivectl(dir.path());
    let next = after_a_restart(&hive, dir.path()).await;
    let before = hive.relay_starts().len();
    assert_eq!(
        offer(&next).await,
        "Start again on the Status page starts bees, bees 2, docs, docs 2 and docs 3"
    );
    runs(&next, &[]).await;
    assert_eq!(hive.relay_starts().len(), before, "nothing starts by itself");
    resume(&next).await.unwrap();
    runs(&next, &ALL).await;
    let mut started: Vec<_> =
        hive.relay_starts()[before..].iter().map(|(name, _)| name.clone()).collect();
    started.sort();
    assert_eq!(started, ALL);
    assert_eq!(state(&next).await.get("copies_short"), None);
}

#[tokio::test]
async fn the_number_chosen_before_the_resume_counts() {
    for (number, names, said) in [
        (1, &["bees", "bees.2", "docs"][..], "bees, bees 2 and docs"),
        (2, &["bees", "bees.2", "docs", "docs.2"][..], "bees, bees 2, docs and docs 2"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let hive = hivectl(dir.path());
        let next = after_a_restart(&hive, dir.path()).await;
        send(&next, copies("docs", number)).await.unwrap();
        let says = format!("Start again on the Status page starts {said}");
        assert_eq!(offer(&next).await, says);
        resume(&next).await.unwrap();
        runs(&next, names).await;
    }
}

#[tokio::test]
async fn a_copy_that_was_not_there_before_the_restart_starts_too() {
    let dir = tempfile::tempdir().unwrap();
    let hive = hivectl(dir.path());
    let next = after_a_restart(&hive, dir.path()).await;
    send(&next, copies("bees", 1)).await.unwrap();
    resume(&next).await.unwrap();
    runs(&next, &["bees", "docs", "docs.2", "docs.3"]).await;
    next.shutdown_gracefully().await.unwrap();
    let last = service(&hive, dir.path()).await;
    send(&last, copies("bees", 2)).await.unwrap();
    resume(&last).await.unwrap();
    runs(&last, &ALL).await;
}

#[tokio::test]
async fn copies_without_room_in_memory_do_not_come_back_and_that_is_said() {
    let dir = tempfile::tempdir().unwrap();
    let hive = hivectl(dir.path());
    let next = after_a_restart(&hive, dir.path()).await;
    // Room for the two relays, for the copy of bees and for one of docs.
    hive.set_free_memory_gb(17);
    resume(&next).await.unwrap();
    runs(&next, &["bees", "bees.2", "docs", "docs.2"]).await;
    let short = "docs 3 did not start: it may use 4 GB of memory, and this computer has room for 1 GB.";
    assert_eq!(state(&next).await["copies_short"], json!({"docs": short}));

}

#[tokio::test]
async fn a_copy_does_not_come_back_without_its_relay() {
    let dir = tempfile::tempdir().unwrap();
    let hive = hivectl(dir.path());
    let first = all_run(&hive, dir.path()).await;
    let stop = json!({"type": "Quit", "relay": "docs", "finish_first": false});
    send(&first, stop).await.unwrap();
    runs(&first, &["bees", "bees.2", "docs.2", "docs.3"]).await;
    first.shutdown_gracefully().await.unwrap();

    let next = service(&hive, dir.path()).await;
    let says = "Start again on the Status page starts bees and bees 2";
    assert_eq!(offer(&next).await, says);
    resume(&next).await.unwrap();
    runs(&next, &["bees", "bees.2"]).await;
}

#[test]
fn a_copy_that_ended_while_no_service_ran_is_missed_at_its_relay() {
    let dir = tempfile::tempdir().unwrap();
    let hive = hivectl(dir.path());
    // A service in a runtime of its own ends with it, as one that is killed.
    let runtime = || tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    runtime().block_on(async { drop(all_run(&hive, dir.path()).await) });
    hive.relay_stop("docs.2").unwrap();
    let before = hive.relay_starts().len();
    runtime().block_on(async {
        let next = service(&hive, dir.path()).await;
        runs(&next, &["bees", "bees.2", "docs", "docs.3"]).await;
        let state = state(&next).await;
        assert_eq!(state["copies_short"], json!({"docs": "docs 2 stopped: The relay stopped."}));
        assert_eq!(hive.relay_starts().len(), before, "nothing starts by itself");
    });
}

#[tokio::test]
async fn the_card_beside_a_relay_that_runs_names_each_copy() {
    let dir = tempfile::tempdir().unwrap();
    let hive = hivectl(dir.path());
    let next = after_a_restart(&hive, dir.path()).await;
    send(&next, json!({"type": "Start"})).await.unwrap();
    runs(&next, &ALL[..2]).await;
    assert_eq!(state(&next).await["not_started_again"], json!(["docs", "docs.2", "docs.3"]));
    resume(&next).await.unwrap();
    runs(&next, &ALL).await;
    assert_eq!(state(&next).await.get("not_started_again"), None);
}
