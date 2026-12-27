//! After a logout or a restart "Resume lending" starts the relays again that
//! ran until then, and no other one.

use forager_core::hive::fake::FakeHiveClient;
use forager_core::hive::{Hive, RelayModel};
use forager_core::join::CONSENT_STATEMENT_NUMBER;
use forager_core::protocol::{AuthToken, Command};
use forager_core::service::socket::SocketConfig;
use forager_core::service::{ForagerService, ServiceCommand, ServiceOptions};
use forager_core::state::{CheckResult, SetupPrerequisites};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

const ALL: [&str; 3] = ["bees", "docs", "scan"];
const OWN_ONLY: &str = "Choose Resume lending on the Status page";

/// hivectl with the hive `bees` and its saved relays `docs` and `scan`.
fn hivectl(dir: &Path) -> Arc<FakeHiveClient> {
    let hive = FakeHiveClient::new();
    hive.add_joined_externally("bees", "https://hub.example.com");
    hive.set_active_profile("bees");
    for name in ["docs", "scan"] {
        let model = RelayModel { model: "claude-opus-5-5", effort: "high" };
        hive.hive_add_relay("bees", name, "claude", model).unwrap();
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

/// Send `command` as the window writes it.
async fn send(service: &ForagerService, command: Value) {
    let shown = command.to_string();
    let command: Command = serde_json::from_value(command).expect("the service knows the command");
    let answer = service.send_command(ServiceCommand::from(command)).await;
    assert!(answer.is_ok(), "{shown}: {answer:?}");
}

/// Do `work` in a runtime of its own. That ends with it, and so does every task
/// of a service in it, as with a process that is killed.
fn killed<F: Future<Output = ()>>(work: impl FnOnce() -> F + Send) {
    std::thread::scope(|scope| {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        scope.spawn(move || runtime.block_on(work()));
    });
}

async fn start(service: &ForagerService, relays: &[&str]) {
    for relay in relays {
        let own = json!({"type": "Start"});
        send(service, if *relay == "bees" { own } else { json!({"type": "Start", "relay": relay}) })
            .await;
    }
}

/// The relays hivectl runs.
fn running(hive: &FakeHiveClient) -> Vec<&'static str> {
    ALL.into_iter().filter(|name| hive.relay_status(name).unwrap().status != "stopped").collect()
}

/// What the page says to do after "Lending is paused after a restart", or
/// nothing when it does not say that.
async fn paused(service: &ForagerService) -> Option<String> {
    let state = serde_json::to_value(service.get_state().await).unwrap();
    let action = state["reason"]["LendingPausedAfterRestart"]["action"].as_str()?;
    assert_eq!(state["mode"], "NeedsAttention");
    Some(action.to_string())
}

#[tokio::test]
async fn the_relays_that_ran_until_a_logout_are_started_again() {
    for (ran, says) in [
        (&["bees"][..], OWN_ONLY),
        (&["docs"][..], "Resume lending on the Status page starts docs again"),
        (&["bees", "docs"][..], "Resume lending on the Status page starts bees and docs again"),
        (&ALL[..], "Resume lending on the Status page starts bees, docs and scan again"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let hive = hivectl(dir.path());
        let first = service(&hive, dir.path()).await;
        start(&first, ran).await;
        assert_eq!(running(&hive), ran);
        first.shutdown_gracefully().await.unwrap();
        assert!(running(&hive).is_empty());

        // They are not forgotten either when the computer restarts once more.
        service(&hive, dir.path()).await.shutdown_gracefully().await.unwrap();
        let next = service(&hive, dir.path()).await;
        assert_eq!(paused(&next).await.as_deref(), Some(says), "{ran:?} ran");
        assert!(running(&hive).is_empty(), "nothing starts by itself");
        send(&next, json!({"type": "ResumeLending"})).await;
        assert_eq!(running(&hive), ran);
        assert_eq!(paused(&next).await, None);
    }
}

#[tokio::test]
async fn a_relay_that_was_stopped_is_not_started_again() {
    // The hive's own relay is stopped, and docs goes on until the logout.
    let dir = tempfile::tempdir().unwrap();
    let hive = hivectl(dir.path());
    let first = service(&hive, dir.path()).await;
    start(&first, &["bees", "docs"]).await;
    send(&first, json!({"type": "Quit", "finish_first": false, "relay": "bees"})).await;
    assert_eq!(running(&hive), ["docs"]);
    first.shutdown_gracefully().await.unwrap();
    let next = service(&hive, dir.path()).await;
    let says = "Resume lending on the Status page starts docs again";
    assert_eq!(paused(&next).await.as_deref(), Some(says));

    // Stop contributing takes the offer back for good.
    send(&next, json!({"type": "Quit", "finish_first": false})).await;
    next.shutdown_gracefully().await.unwrap();
    assert_eq!(paused(&service(&hive, dir.path()).await).await, None);
}

#[tokio::test(start_paused = true)]
async fn a_relay_that_works_or_has_ended_is_no_reason_to_resume() {
    // The service was lost and docs works on.
    let dir = tempfile::tempdir().unwrap();
    let hive = hivectl(dir.path());
    killed(|| async { start(&service(&hive, dir.path()).await, &["docs"]).await });
    let next = service(&hive, dir.path()).await;
    assert_eq!(running(&hive), ["docs"]);
    assert_eq!(paused(&next).await, None, "docs works");

    // docs ends by itself, and Forager sees it at its next check.
    hive.relay_stop("docs").unwrap();
    tokio::time::sleep(Duration::from_secs(20)).await;
    next.shutdown_gracefully().await.unwrap();
    let last = service(&hive, dir.path()).await;
    assert_eq!(paused(&last).await, None, "docs had ended");
}
