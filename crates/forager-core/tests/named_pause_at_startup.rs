//! A pause or a resume of a relay the contributor added, sent while the
//! service, just started, still looks for the relays that ran before.

use forager_core::hive::fake::FakeHiveClient;
use forager_core::join::CONSENT_STATEMENT_NUMBER;
use forager_core::protocol::AuthToken;
use forager_core::service::socket::SocketConfig;
use forager_core::service::{ForagerService, ServiceCommand, ServiceOptions};
use serde_json::json;
use std::sync::Arc;
use tokio::time::Duration;

/// Send `command` to a service that has just started and finds the added relay
/// `docs` running, paused or not. Returns the answer, and whether `docs` is
/// paused after it.
async fn send_at_startup(command: ServiceCommand, paused: bool) -> (Result<(), String>, bool) {
    let dir = tempfile::tempdir().unwrap();
    let settings = dir.path().join("settings.json");
    let consent = json!({"statement": CONSENT_STATEMENT_NUMBER, "given_at": 1_798_000_000});
    let saved = json!({
        "start_at_login": false, "quota_reserve_percent": 20, "consent": consent,
        "named_running": {"docs": "claude"},
    });
    std::fs::write(&settings, saved.to_string()).unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    hive.add_joined_externally("bees", "https://hub.example.com");
    hive.start_relay_externally("docs");
    if paused {
        let mut status = hive.get_relay_status();
        status.status = "paused".into();
        hive.set_relay_status(status);
        hive.set_relay_paused(true);
    }
    // The search asks for each relay's status, so it still runs when the
    // command arrives.
    hive.set_delay("relay_status", Duration::from_millis(200));
    let options = ServiceOptions { hive: Some(hive.clone()), settings_file: Some(settings) };
    let config = SocketConfig::in_dir(dir.path(), AuthToken::new());
    let service = ForagerService::start_with(config, options).await.unwrap();

    let answer = service.send_command(command).await.map_err(|e| e.to_string());
    (answer, hive.is_relay_paused())
}

#[tokio::test]
async fn a_pause_during_startup_pauses_the_added_relay_that_is_found() {
    let pause = ServiceCommand::PauseNamed { name: "docs".into() };
    assert_eq!(send_at_startup(pause, false).await, (Ok(()), true));
}

#[tokio::test]
async fn a_resume_during_startup_resumes_the_added_relay_that_is_found() {
    let resume = ServiceCommand::ResumeNamed { name: "docs".into() };
    assert_eq!(send_at_startup(resume, true).await, (Ok(()), false));
}
