//! A relay that outlived its service is found with its task paused. Resume goes
//! on with it: it needs the agreement, and not the key of a new start.

use forager_core::hive::fake::FakeHiveClient;
use forager_core::hive::{Hive, RelayModel, RelayStatus};
use forager_core::join::CONSENT_STATEMENT_NUMBER;
use forager_core::keys::{FakeSecretStore, ToolKeys};
use forager_core::protocol::{AuthToken, Command};
use forager_core::service::socket::SocketConfig;
use forager_core::service::{ForagerService, ServiceCommand, ServiceOptions};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use tokio::time::{Duration, sleep, timeout};

/// The hive's own relay, an added one, and a copy of that.
const RELAYS: [&str; 3] = ["bees", "docs", "docs.2"];

/// Send `command` as the window writes it. The error is the text it was refused
/// with.
async fn send(service: &ForagerService, command: Value) -> Result<(), String> {
    let command: Command = serde_json::from_value(command).expect("the service knows the command");
    service.send_command(ServiceCommand::from(command)).await.map(drop).map_err(|e| e.to_string())
}

fn to(relay: &str, command: &str) -> Value {
    if relay == "bees" { json!({"type": command}) } else { json!({"type": command, "relay": relay}) }
}

/// hivectl with the hive `bees`, its relay `docs` and a paused task on `relay`,
/// which outlived the service that started it.
fn paused(relay: &str, dir: &Path, mut settings: Value) -> Arc<FakeHiveClient> {
    let hive = FakeHiveClient::new();
    hive.add_joined_externally("bees", "https://hub.example.com");
    hive.set_active_profile("bees");
    let model = RelayModel { model: "claude-opus-5-5", effort: "high" };
    hive.hive_add_relay("bees", "docs", "claude", model).unwrap();
    let mut status = serde_json::to_value(hive.get_relay_status()).unwrap();
    status["status"] = json!("paused");
    status["idle_reason"] = json!("pause_requested");
    status["current_task"] = json!({
        "repository": "example/repo", "issue_or_pr": "7", "started_at": "2026-12-26T10:00:00Z",
        // Far away, so the first check does not hand the task back.
        "hold_deadline": "2100-01-01T00:00:00Z",
    });
    let status: RelayStatus = serde_json::from_value(status).unwrap();
    hive.start_relay_externally(relay);
    hive.set_named_relay_status(relay, status);
    if relay != "bees" {
        settings["named_running"][relay] = json!("claude");
        settings["relay_copies"] = json!({"docs": 2});
    }
    std::fs::write(dir.join("settings.json"), settings.to_string()).unwrap();
    Arc::new(hive)
}

/// The next service, past its search for running relays.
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

async fn mode(service: &ForagerService, relay: &str) -> String {
    let state = serde_json::to_value(service.get_state().await).unwrap();
    let own = (relay == "bees").then_some(&state);
    let row = || state["relays"].as_array()?.iter().find(|row| row["name"] == relay);
    own.or_else(row).and_then(|of| of["mode"].as_str()).unwrap_or("gone").to_string()
}

/// Wait until the service supervises `relay` and shows its pause.
async fn found_paused(service: &ForagerService, relay: &str) {
    let found = timeout(Duration::from_secs(10), async {
        while mode(service, relay).await != "Paused" {
            sleep(Duration::from_millis(10)).await;
        }
    });
    let found = found.await.is_ok();
    let state = serde_json::to_value(service.get_state().await).unwrap();
    assert!(found, "{relay} is not found with its task paused: {state}");
}

/// Who agreed to the first statement is asked again. A paused task that is
/// still there waits for the answer, on every relay alike.
#[tokio::test]
async fn a_paused_task_waits_for_the_new_agreement() {
    let (mut before, mut after) = (Vec::new(), Vec::new());
    for relay in RELAYS {
        let dir = tempfile::tempdir().unwrap();
        let settings = json!({
            "start_at_login": false, "quota_reserve_percent": 20, "chosen_hive": "bees",
            "lending_for": "bees", "consent": {"statement": 1, "given_at": 1_798_000_000},
            "named_running": {},
        });
        let hive = paused(relay, dir.path(), settings);
        let service = service(&hive, dir.path()).await;
        found_paused(&service, relay).await;

        let refused = send(&service, to(relay, "Resume")).await.err().unwrap_or_default();
        before.push((relay, refused.contains("CONSENT_NEEDED"), mode(&service, relay).await));

        let agree = json!({"type": "GiveConsent", "statement": CONSENT_STATEMENT_NUMBER});
        send(&service, agree).await.unwrap();
        let refused = send(&service, to(relay, "Resume")).await.err();
        after.push((relay, refused, mode(&service, relay).await));
        service.shutdown().await.unwrap();
    }
    assert_eq!(before, RELAYS.map(|relay| (relay, true, "Paused".to_string())));
    assert_eq!(after, RELAYS.map(|relay| (relay, None, "Working".to_string())));
}

/// A relay keeps the key it was started with. One removed in Preferences while
/// its task is paused is missing for the next start only.
#[tokio::test]
async fn a_paused_task_goes_on_after_its_key_was_removed() {
    let mut seen = Vec::new();
    for relay in RELAYS {
        let dir = tempfile::tempdir().unwrap();
        let settings = json!({
            "start_at_login": false, "quota_reserve_percent": 20, "chosen_hive": "bees",
            "lending_for": "bees", "tool": "openrouter",
            "consent": {"statement": CONSENT_STATEMENT_NUMBER, "given_at": 1_798_000_000},
            "default_models": {"openrouter": {"model": "anthropic/claude-opus-5.5", "effort": "high"}},
            "named_running": {},
        });
        let hive = paused(relay, dir.path(), settings);
        let keys = ToolKeys::new(Arc::new(FakeSecretStore::default()), dir.path().join("tool-keys.json"));
        hive.set_tool_keys(Arc::new(keys));
        let service = service(&hive, dir.path()).await;
        found_paused(&service, relay).await;
        let refused = send(&service, to(relay, "Resume")).await.err();
        seen.push((relay, refused, mode(&service, relay).await));

        // The next start needs the key.
        send(&service, json!({"type": "Quit", "finish_first": false})).await.unwrap();
        let refused = send(&service, json!({"type": "Start"})).await.unwrap_err();
        assert!(refused.contains("TOOL_KEY_NEEDED"), "{refused}");
        service.shutdown().await.unwrap();
    }
    assert_eq!(seen, RELAYS.map(|relay| (relay, None, "Working".to_string())));
}
