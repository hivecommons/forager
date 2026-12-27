//! A lost service leaves its relays running. The next one finds them again
//! also when hivectl does not answer the first time, and ends no task for it.

use forager_core::hive::fake::FakeHiveClient;
use forager_core::hive::{Hive, HiveError, RelayModel, RelayStatus};
use forager_core::join::CONSENT_STATEMENT_NUMBER;
use forager_core::protocol::AuthToken;
use forager_core::service::socket::SocketConfig;
use forager_core::service::{ForagerService, ServiceCommand, ServiceOptions};
use forager_core::state::{CheckResult, SetupPrerequisites};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

/// The hive's own relay, and one from Your relays.
const BOTH: [&str; 2] = ["bees", "docs"];

/// A service that finds what an earlier one left in `dir`.
async fn service(hive: &Arc<FakeHiveClient>, dir: &Path) -> ForagerService {
    let options =
        ServiceOptions { hive: Some(hive.clone()), settings_file: Some(dir.join("settings.json")) };
    // Each service has a socket of its own: a lost one leaves its behind.
    let socket = tempfile::tempdir().unwrap().keep();
    let config = SocketConfig::in_dir(&socket, AuthToken::new());
    let service = ForagerService::start_with(config, options).await.unwrap();
    let checks = SetupPrerequisites {
        container_runtime: CheckResult::Ok,
        hivectl: CheckResult::Ok,
        github_signin: CheckResult::Ok,
        claude_signin: CheckResult::Ok,
    };
    service.send_command(ServiceCommand::UpdateSetup { checks }).await.unwrap();
    // A command for a relay waits until the search is over.
    let _ = service.send_command(ServiceCommand::SetNoNewTasks { enabled: false }).await;
    service
}

/// Do `work` in a runtime of its own. That ends with it, and so does every task
/// of a service in it, as with a process that is killed.
fn killed<F: Future<Output = ()>>(work: impl FnOnce() -> F + Send) {
    std::thread::scope(|scope| {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        scope.spawn(move || runtime.block_on(work()));
    });
}

/// hivectl with both relays, each on a task, after their service was lost.
fn lost(dir: &Path) -> Arc<FakeHiveClient> {
    let hive = FakeHiveClient::new();
    hive.add_joined_externally("bees", "https://hub.example.com");
    hive.set_active_profile("bees");
    let model = RelayModel { model: "claude-opus-5-5", effort: "high" };
    hive.hive_add_relay("bees", "docs", "claude", model).unwrap();
    let hive = Arc::new(hive);
    let consent = json!({"statement": CONSENT_STATEMENT_NUMBER, "given_at": 1_798_000_000});
    let saved = json!({"start_at_login": false, "quota_reserve_percent": 20, "consent": consent});
    std::fs::write(dir.join("settings.json"), saved.to_string()).unwrap();
    killed(|| async {
        let service = service(&hive, dir).await;
        service.send_command(ServiceCommand::Start).await.unwrap();
        service.send_command(ServiceCommand::StartNamed { name: "docs".into() }).await.unwrap();
    });
    let mut status = serde_json::to_value(hive.get_relay_status()).unwrap();
    status["status"] = json!("working");
    status["current_task"] = json!({
        "repository": "example/repo", "issue_or_pr": "7", "started_at": "2026-12-26T10:00:00Z",
    });
    both_say(&hive, &status);
    hive
}

fn both_say(hive: &FakeHiveClient, status: &Value) {
    let status: RelayStatus = serde_json::from_value(status.clone()).unwrap();
    hive.set_relay_status(status.clone());
    hive.set_named_relay_status("docs", status);
}

fn no_answer() -> HiveError {
    HiveError::Other("hivectl did not answer in time".into())
}

/// Long enough for the next check, which comes every 15 seconds.
async fn next_check() {
    tokio::time::sleep(Duration::from_secs(20)).await;
}

/// The relays the service supervises.
async fn supervised(service: &ForagerService) -> Vec<String> {
    let state = serde_json::to_value(service.get_state().await).unwrap();
    let rows = state["relays"].as_array().cloned().unwrap_or_default();
    let runs = rows.iter().filter(|row| row["relay"]["status"] != "stopped");
    runs.map(|row| row["name"].as_str().unwrap().into()).collect()
}

/// The relays hivectl runs.
fn running(hive: &FakeHiveClient) -> Vec<&'static str> {
    BOTH.into_iter().filter(|name| hive.relay_status(name).unwrap().status != "stopped").collect()
}

#[tokio::test(start_paused = true)]
async fn relays_are_found_later_when_hivectl_did_not_answer() {
    for failing in ["capabilities", "relay_status", "joined_hives"] {
        let dir = tempfile::tempdir().unwrap();
        let hive = lost(dir.path());
        hive.set_fail(failing, no_answer());
        let next = service(&hive, dir.path()).await;
        next_check().await;
        hive.clear_fail(failing);
        next_check().await;
        assert_eq!(supervised(&next).await, BOTH, "after {failing} failed");
        assert_eq!(running(&hive), BOTH);
        assert_eq!(hive.relay_start_calls(), 2, "a relay was started again");
    }
}

/// hivectl answers, but says that it could not find out.
#[tokio::test(start_paused = true)]
async fn relays_are_found_later_when_hivectl_did_not_know() {
    let dir = tempfile::tempdir().unwrap();
    let hive = lost(dir.path());
    let works = serde_json::to_value(hive.get_relay_status()).unwrap();
    let mut unknown = works.clone();
    unknown["status"] = json!("error");
    unknown["idle_reason"] = json!("status_unavailable");
    unknown["current_task"] = Value::Null;
    unknown["quota"] = Value::Null;
    both_say(&hive, &unknown);
    let next = service(&hive, dir.path()).await;
    assert_eq!(running(&hive), BOTH, "their tasks were cut off");
    both_say(&hive, &works);
    next_check().await;
    assert_eq!(supervised(&next).await, BOTH);
}

#[tokio::test(start_paused = true)]
async fn a_hive_whose_version_cannot_be_read_keeps_its_relays() {
    let dir = tempfile::tempdir().unwrap();
    let hive = lost(dir.path());
    hive.set_fail("hive_version", no_answer());
    let next = service(&hive, dir.path()).await;
    next_check().await;
    assert_eq!(running(&hive), BOTH, "their tasks were cut off");
    assert_eq!(supervised(&next).await, BOTH);

    // Now it can be read. A hive that is too old ends its relays, as before.
    hive.set_hive_version(Some("0.9.0"));
    hive.clear_fail("hive_version");
    next_check().await;
    assert!(running(&hive).is_empty());
    assert!(supervised(&next).await.is_empty());
}

/// A relay that has to be stopped when it is found, and does not stop.
#[tokio::test(start_paused = true)]
async fn a_relay_that_does_not_stop_when_it_is_found_is_stopped_later() {
    let dir = tempfile::tempdir().unwrap();
    let hive = lost(dir.path());
    hive.set_hive_version(Some("0.9.0"));
    hive.set_fail("relay_stop", no_answer());
    let _next = service(&hive, dir.path()).await;
    assert_eq!(running(&hive), BOTH);
    hive.clear_fail("relay_stop");
    next_check().await;
    assert!(running(&hive).is_empty());
}

#[tokio::test(start_paused = true)]
async fn stop_and_quit_reach_a_relay_that_hivectl_did_not_answer_about() {
    // Stop all, and the relays are found by the same service.
    let dir = tempfile::tempdir().unwrap();
    let hive = lost(dir.path());
    hive.set_fail("relay_status", no_answer());
    let next = service(&hive, dir.path()).await;
    next.send_command(ServiceCommand::Quit { finish_first: false }).await.unwrap();
    hive.clear_fail("relay_status");
    next_check().await;
    assert!(running(&hive).is_empty(), "Stop did not reach {:?}", running(&hive));
    assert!(supervised(&next).await.is_empty());

    // Quit Forager, and only the next service finds them.
    let dir = tempfile::tempdir().unwrap();
    let hive = lost(dir.path());
    hive.set_fail("relay_status", no_answer());
    killed(|| async {
        let next = service(&hive, dir.path()).await;
        let quit = ServiceCommand::Exit { finish_first: false, anyway: false };
        next.send_command(quit).await.unwrap();
    });
    hive.clear_fail("relay_status");
    let last = service(&hive, dir.path()).await;
    next_check().await;
    assert!(running(&hive).is_empty(), "Quit did not reach {:?}", running(&hive));
    assert!(supervised(&last).await.is_empty());
}

/// A relay that ended by itself is not asked about for good, and not started.
#[tokio::test(start_paused = true)]
async fn a_relay_that_has_ended_is_forgotten() {
    let dir = tempfile::tempdir().unwrap();
    let hive = lost(dir.path());
    hive.set_fail("relay_status", no_answer());
    let next = service(&hive, dir.path()).await;
    hive.clear_fail("relay_status");
    for name in BOTH {
        hive.relay_stop(name).unwrap();
    }
    next_check().await;
    let asked = hive.relay_status_names().len();
    next_check().await;
    assert_eq!(hive.relay_status_names().len(), asked);
    assert!(supervised(&next).await.is_empty());
    assert_eq!(hive.relay_start_calls(), 2);
}
