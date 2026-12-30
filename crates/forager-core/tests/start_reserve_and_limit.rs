//! The share of the usage that the contributor keeps, and the number of new
//! tasks a relay may take, are promises: every relay gets both at its start,
//! and a share changed later counts for the relays that run already.

use forager_core::hive::fake::FakeHiveClient;
use forager_core::hive::{Hive, RelayModel};
use forager_core::join::CONSENT_STATEMENT_NUMBER;
use forager_core::protocol::AuthToken;
use forager_core::service::socket::SocketConfig;
use forager_core::service::state_machine::ServiceStateMachine;
use forager_core::service::{ForagerService, ServiceCommand, ServiceOptions};
use forager_core::state::{CheckResult, SetupPrerequisites};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::broadcast;
use tokio::time::{Duration, timeout};

/// hivectl with the hive `bees` and its saved relay `docs`, which runs `tool`.
fn hivectl(tool: &str) -> Arc<FakeHiveClient> {
    let hive = FakeHiveClient::new();
    hive.add_joined_externally("bees", "https://hub.example.com");
    hive.set_active_profile("bees");
    let model = RelayModel { model: "some-model", effort: "high" };
    hive.hive_add_relay("bees", "docs", tool, model).unwrap();
    Arc::new(hive)
}

/// Saved in `dir`: Pi for the hive's own relay, 45 % kept, 5 new tasks for Pi,
/// and the agreement. Neither number is the default.
fn settings(dir: &Path) -> PathBuf {
    let file = dir.join("settings.json");
    let saved = json!({
        "start_at_login": false, "tool": "pi", "quota_reserve_percent": 45,
        "task_limits": {"pi": 5},
        "consent": {"statement": CONSENT_STATEMENT_NUMBER, "given_at": 1_798_000_000},
    });
    std::fs::write(&file, saved.to_string()).unwrap();
    file
}

fn setup() -> ServiceCommand {
    let ok = || CheckResult::Ok;
    let checks = SetupPrerequisites {
        container_runtime: ok(),
        hivectl: ok(),
        github_signin: ok(),
        claude_signin: ok(),
    };
    ServiceCommand::UpdateSetup { checks }
}

fn start_docs() -> ServiceCommand {
    ServiceCommand::StartNamed { name: "docs".into() }
}

/// What hivectl was given for the one relay that `start` starts, as a window
/// starts it: its name, the reserve and the number of new tasks.
async fn given_by(start: ServiceCommand) -> (String, Vec<u8>, Vec<Option<u32>>) {
    let (dir, hive) = (tempfile::tempdir().unwrap(), hivectl("pi"));
    let options =
        ServiceOptions { hive: Some(hive.clone()), settings_file: Some(settings(dir.path())) };
    let config = SocketConfig::in_dir(dir.path(), AuthToken::new());
    let service = ForagerService::start_with(config, options).await.unwrap();
    service.send_command(setup()).await.unwrap();
    service.send_command(start).await.unwrap();
    let started = timeout(Duration::from_secs(10), async {
        while hive.relay_starts().is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    });
    started.await.expect("no relay was started");
    let name = hive.relay_starts()[0].0.clone();
    (name, hive.relay_start_reserves(), hive.relay_start_task_limits())
}

#[tokio::test]
async fn the_hives_own_relay_starts_with_the_saved_reserve_and_task_limit() {
    let given = given_by(ServiceCommand::Start).await;
    assert_eq!(given, ("bees".into(), vec![45], vec![Some(5)]));
}

#[tokio::test]
async fn a_named_relay_starts_with_the_saved_reserve_and_task_limit() {
    let given = given_by(start_docs()).await;
    assert_eq!(given, ("docs".into(), vec![45], vec![Some(5)]));
}

/// 48 % is left: more than the 45 % that the relay was started with, less than
/// the 50 % chosen while it runs.
#[tokio::test]
async fn a_reserve_raised_later_holds_a_named_relay_that_runs() {
    let (dir, hive) = (tempfile::tempdir().unwrap(), hivectl("claude"));
    let mut now = hive.get_relay_status();
    now.quota.as_mut().unwrap().left_percent = Some(48);
    hive.set_relay_status(now);
    let (tx, _rx) = broadcast::channel(16);
    let mut sm = ServiceStateMachine::new(AuthToken::new(), tx)
        .with_hive(hive.clone())
        .with_settings_file(settings(dir.path()));
    let join = ServiceCommand::JoinHive {
        hub: "https://hub.example.com".into(),
        address: None,
        hive: "bees".into(),
    };
    for command in [join, setup(), start_docs()] {
        sm.handle_command(command).await.unwrap();
    }
    sm.poll_relay().await;
    assert_eq!(hive.get_relay_status().status, "ready");

    let raise =
        ServiceCommand::UpdateSettings { quota_reserve_percent: Some(50), start_at_login: None, skin: None };
    sm.handle_command(raise).await.unwrap();
    sm.poll_relay().await;
    assert_eq!(hive.get_relay_status().status, "draining");
    assert_eq!(hive.relay_start_reserves(), [45]);
}
