//! A relay that takes no new tasks and has none stays that way when the service
//! is lost. The next service has to see it, and to be able to end it. hivectl
//! calls such a relay `idle`, for the reason `drained`; `draining` is only one
//! that still finishes a task.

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

/// hivectl with the hive `bees` and its saved relay `docs`.
fn hivectl() -> Arc<FakeHiveClient> {
    let hive = FakeHiveClient::new();
    hive.add_joined_externally("bees", "https://hub.example.com");
    hive.set_active_profile("bees");
    let model = RelayModel { model: "claude-opus-5-5", effort: "high" };
    hive.hive_add_relay("bees", "docs", "claude", model).unwrap();
    Arc::new(hive)
}

async fn send(service: &ForagerService, command: Value) {
    let command: Command = serde_json::from_value(command).unwrap();
    service.send_command(ServiceCommand::from(command)).await.unwrap();
}

/// A service with its settings in `dir`.
async fn service(hive: &Arc<FakeHiveClient>, dir: &Path) -> ForagerService {
    let settings = dir.join("settings.json");
    if !settings.exists() {
        let consent = json!({"statement": CONSENT_STATEMENT_NUMBER, "given_at": 1_798_000_000});
        let saved = json!({"start_at_login": false, "quota_reserve_percent": 20, "consent": consent});
        std::fs::write(&settings, saved.to_string()).unwrap();
    }
    let options = ServiceOptions { hive: Some(hive.clone()), settings_file: Some(settings) };
    // Each service has a socket of its own: a lost one leaves its behind.
    let socket = tempfile::tempdir().unwrap().keep();
    let config = SocketConfig::in_dir(&socket, AuthToken::new());
    let service = ForagerService::start_with(config, options).await.unwrap();
    let checks = json!({
        "container_runtime": "Ok", "hivectl": "Ok", "github_signin": "Ok", "claude_signin": "Ok",
    });
    send(&service, json!({"type": "UpdateSetup", "checks": checks})).await;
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

/// The mode shown for the hive's own relay, or for the relay `docs`.
async fn mode(service: &ForagerService, relay: Option<&str>) -> Value {
    let state = serde_json::to_value(service.get_state().await).unwrap();
    let Some(name) = relay else { return state["mode"].clone() };
    let rows = state["relays"].as_array().cloned().unwrap_or_default();
    rows.into_iter().find(|row| row["name"] == name).map_or(Value::Null, |row| row["mode"].clone())
}

/// Wait until the new service has found the relay.
async fn found(service: &ForagerService, relay: Option<&str>) {
    let seen = timeout(Duration::from_secs(10), async {
        loop {
            let state = serde_json::to_value(service.get_state().await).unwrap();
            let shown = match relay {
                None => !state["relay"].is_null(),
                Some(_) => mode(service, relay).await != Value::Null,
            };
            if shown {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    });
    seen.await.expect("the running relay was not found");
}

/// What hivectl says about the relay, as (state, reason).
fn said(hive: &FakeHiveClient, relay: Option<&str>) -> (String, Option<String>) {
    let status = hive.relay_status(relay.unwrap_or("bees")).unwrap();
    (status.status, status.idle_reason)
}

#[tokio::test]
async fn no_new_tasks_is_still_on_after_the_service_was_lost() {
    for relay in [None, Some("docs")] {
        let dir = tempfile::tempdir().unwrap();
        let hive = hivectl();
        // Nothing stops the relay.
        killed(|| async {
            let lost = service(&hive, dir.path()).await;
            send(&lost, json!({"type": "Start", "relay": relay})).await;
            send(&lost, json!({"type": "NoNewTasks", "relay": relay})).await;
        });
        assert_eq!(said(&hive, relay), ("idle".into(), Some("drained".into())), "{relay:?}");

        let next = service(&hive, dir.path()).await;
        found(&next, relay).await;
        assert_eq!(mode(&next, relay).await, "Draining", "{relay:?}: shown as if it takes tasks");
        send(&next, json!({"type": "AllowNewTasks", "relay": relay})).await;
        assert_ne!(said(&hive, relay).1.as_deref(), Some("drained"), "{relay:?} stays drained");
    }
}

/// Forager held the relay itself, for the quota, and the quota was reset while
/// no service ran. hivectl does not say who held it, so the contributor sees
/// "No new tasks", as with a relay that has a task, and can end it.
#[tokio::test]
async fn a_relay_held_for_the_quota_can_be_released_after_the_reset() {
    let left = |hive: &FakeHiveClient, percent: u8| {
        let mut status = hive.get_relay_status();
        status.quota.as_mut().unwrap().left_percent = Some(percent);
        hive.set_relay_status(status);
    };
    let dir = tempfile::tempdir().unwrap();
    let hive = hivectl();
    left(&hive, 20);
    killed(|| async { send(&service(&hive, dir.path()).await, json!({"type": "Start"})).await });
    assert_eq!(said(&hive, None), ("idle".into(), Some("drained".into())));
    left(&hive, 100);

    let next = service(&hive, dir.path()).await;
    found(&next, None).await;
    assert_eq!(mode(&next, None).await, "Draining", "shown as if it takes tasks");
    send(&next, json!({"type": "AllowNewTasks"})).await;
    assert_ne!(said(&hive, None).1.as_deref(), Some("drained"), "the relay stays drained");
}
