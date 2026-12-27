//! A service that is lost leaves its relays running. The next one supervises
//! the named ones again, as it does the hive's own.

use forager_core::hive::fake::FakeHiveClient;
use forager_core::hive::{Hive, RelayModel, RelayTask};
use forager_core::join::CONSENT_STATEMENT_NUMBER;
use forager_core::protocol::AuthToken;
use forager_core::service::socket::SocketConfig;
use forager_core::service::{ForagerService, ServiceCommand, ServiceOptions};
use forager_core::state::{CheckResult, SetupPrerequisites};
use serde_json::Value;
use std::path::Path;
use std::sync::Arc;
use tokio::time::{Duration, timeout};

/// hivectl with the hive `bees` and its saved relays `docs` and `scan`.
fn hivectl() -> Arc<FakeHiveClient> {
    let hive = FakeHiveClient::new();
    hive.add_joined_externally("bees", "https://hub.example.com");
    hive.set_active_profile("bees");
    for name in ["docs", "scan"] {
        let model = RelayModel { model: "claude-opus-5-5", effort: "high" };
        hive.hive_add_relay("bees", name, "claude", model).unwrap();
    }
    Arc::new(hive)
}

/// A service with its settings in `dir`, past its search for running relays.
async fn service(hive: &Arc<FakeHiveClient>, dir: &Path) -> ForagerService {
    let settings = dir.join("settings.json");
    if !settings.exists() {
        let saved = r#"{"start_at_login":false,"quota_reserve_percent":20,
            "consent":{"statement":NUMBER,"given_at":1798000000}}"#
            .replace("NUMBER", &CONSENT_STATEMENT_NUMBER.to_string());
        std::fs::write(&settings, saved).unwrap();
    }
    let options = ServiceOptions { hive: Some(hive.clone()), settings_file: Some(settings) };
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

fn start(name: &str) -> ServiceCommand {
    ServiceCommand::StartNamed { name: name.into() }
}

/// The names of the relays the service supervises, with their modes.
async fn relays(service: &ForagerService) -> Vec<(String, String)> {
    let state = serde_json::to_value(service.get_state().await).unwrap();
    let text = |row: &Value, key: &str| row[key].as_str().unwrap_or("").to_string();
    let rows = state["relays"].as_array().cloned().unwrap_or_default();
    rows.iter().map(|row| (text(row, "name"), text(row, "mode"))).collect()
}

async fn wait_for_relays(service: &ForagerService, names: &[&str]) {
    let seen = timeout(Duration::from_secs(10), async {
        loop {
            let now = relays(service).await;
            if now.iter().map(|(name, _)| name.as_str()).eq(names.iter().copied()) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    assert!(seen.is_ok(), "supervised: {:?}", relays(service).await);
}

#[tokio::test]
async fn a_restarted_service_supervises_the_named_relays_it_had_started() {
    let dir = tempfile::tempdir().unwrap();
    let hive = hivectl();
    let lost = service(&hive, dir.path()).await;
    lost.send_command(start("docs")).await.unwrap();
    wait_for_relays(&lost, &["docs"]).await;
    // Its process is gone: nothing stops the relay.
    drop(lost);
    // This one was started in a terminal.
    hive.start_relay_externally("scan");
    hive.set_named_relay_status("scan", hive.get_relay_status());

    let next = service(&hive, dir.path()).await;
    wait_for_relays(&next, &["docs"]).await;
    assert_eq!(hive.relay_start_calls(), 1, "a relay was started again");

    // It is Forager's again, so a stop reaches it, and it stays away.
    next.send_command(ServiceCommand::Quit { finish_first: false }).await.unwrap();
    wait_for_relays(&next, &[]).await;
    assert_eq!(hive.relay_status("docs").unwrap().status, "stopped");
    assert_ne!(hive.relay_status("scan").unwrap().status, "stopped");
    drop(next);
    let last = service(&hive, dir.path()).await;
    assert_eq!(relays(&last).await, []);
}

#[tokio::test]
async fn a_named_relay_that_ended_meanwhile_is_not_started_again() {
    let dir = tempfile::tempdir().unwrap();
    let hive = hivectl();
    let lost = service(&hive, dir.path()).await;
    lost.send_command(start("docs")).await.unwrap();
    wait_for_relays(&lost, &["docs"]).await;
    drop(lost);
    hive.relay_stop("docs").unwrap();

    let next = service(&hive, dir.path()).await;
    assert_eq!(relays(&next).await, []);
    assert_eq!(hive.relay_start_calls(), 1);
}

#[tokio::test]
async fn a_named_relay_that_is_paused_is_found_paused() {
    let dir = tempfile::tempdir().unwrap();
    let hive = hivectl();
    let lost = service(&hive, dir.path()).await;
    lost.send_command(start("docs")).await.unwrap();
    wait_for_relays(&lost, &["docs"]).await;
    drop(lost);
    let mut status = hive.get_relay_status();
    status.status = "paused".into();
    status.current_task = Some(RelayTask {
        repository: "example/repo".into(),
        issue_or_pr: "#1".into(),
        started_at: "2026-07-24T10:00:00Z".into(),
        hold_deadline: None,
    });
    hive.set_named_relay_status("docs", status);

    let next = service(&hive, dir.path()).await;
    wait_for_relays(&next, &["docs"]).await;
    assert_eq!(relays(&next).await, [("docs".to_string(), "Paused".to_string())]);
}
