//! After a logout or a restart "Start again" starts the relays again that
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
const OWN_ONLY: &str = "Choose Start again on the Status page";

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

/// What the page says to do after "Your relays have not started again", or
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
        (&["docs"][..], "Start again on the Status page starts docs"),
        (&["bees", "docs"][..], "Start again on the Status page starts bees and docs"),
        (&ALL[..], "Start again on the Status page starts bees, docs and scan"),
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
    let says = "Start again on the Status page starts docs";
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

/// Both ran until the service was lost. Only docs works on after it.
#[tokio::test]
async fn a_relay_that_ended_with_the_service_is_offered_beside_one_that_works() {
    let dir = tempfile::tempdir().unwrap();
    let hive = hivectl(dir.path());
    killed(|| async { start(&service(&hive, dir.path()).await, &["docs", "scan"]).await });
    hive.relay_stop("scan").unwrap();
    let next = service(&hive, dir.path()).await;
    let says = "Start again on the Status page starts scan";
    assert_eq!(paused(&next).await.as_deref(), Some(says));
    send(&next, json!({"type": "ResumeLending"})).await;
    assert_eq!(running(&hive), ["docs", "scan"]);
    assert_eq!(paused(&next).await, None);
}

/// A service after a logout until which all three ran.
async fn after_a_logout(hive: &Arc<FakeHiveClient>, dir: &Path) -> ForagerService {
    let first = service(hive, dir).await;
    start(&first, &ALL).await;
    first.shutdown_gracefully().await.unwrap();
    service(hive, dir).await
}

#[tokio::test]
async fn starting_one_relay_leaves_the_offer_for_the_others() {
    let dir = tempfile::tempdir().unwrap();
    let hive = hivectl(dir.path());
    let first = service(&hive, dir.path()).await;
    start(&first, &["docs", "scan"]).await;
    first.shutdown_gracefully().await.unwrap();
    let next = service(&hive, dir.path()).await;
    start(&next, &["docs"]).await;
    let says = "Start again on the Status page starts scan";
    assert_eq!(paused(&next).await.as_deref(), Some(says));

    // A relay that is removed is not offered any more.
    send(&next, json!({"type": "RemoveRelay", "name": "scan"})).await;
    let state = serde_json::to_value(next.get_state().await).unwrap();
    assert_eq!((&state["mode"], &state["reason"]), (&json!("Idle"), &Value::Null));
}

#[tokio::test]
async fn another_ai_tool_for_the_hive_leaves_the_offer() {
    let dir = tempfile::tempdir().unwrap();
    let hive = hivectl(dir.path());
    let next = after_a_logout(&hive, dir.path()).await;
    send(&next, json!({"type": "SetTool", "hive": "bees", "tool": "codex"})).await;
    let says = "Start again on the Status page starts bees, docs and scan";
    assert_eq!(paused(&next).await.as_deref(), Some(says));
    send(&next, json!({"type": "ResumeLending"})).await;
    // The hive's own relay has the new tool, and the added ones keep theirs.
    assert_eq!(hive.relay_start_tools()[3..], ["codex", "claude", "claude"]);
}

#[tokio::test]
async fn stop_all_takes_the_offer_away_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let hive = hivectl(dir.path());
    let next = after_a_logout(&hive, dir.path()).await;
    send(&next, json!({"type": "Quit", "finish_first": false})).await;
    assert_eq!(paused(&next).await, None);
    send(&next, json!({"type": "ResumeLending"})).await;
    assert!(running(&hive).is_empty());
}

/// The relays that wait for the agreement are those of the hive before.
#[tokio::test]
async fn the_agreement_for_another_hive_offers_nothing_to_resume() {
    let dir = tempfile::tempdir().unwrap();
    let hive = hivectl(dir.path());
    hive.add_joined_externally("wasps", "https://hub.example.com");
    let first = after_a_logout(&hive, dir.path()).await;
    first.shutdown_gracefully().await.unwrap();
    let file = dir.path().join("settings.json");
    let mut saved: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    saved.as_object_mut().unwrap().remove("consent");
    std::fs::write(&file, saved.to_string()).unwrap();

    let next = service(&hive, dir.path()).await;
    let state = serde_json::to_value(next.get_state().await).unwrap();
    assert!(state["reason"]["ConsentNeeded"].is_object(), "{}", state["reason"]);
    let join = json!({"type": "JoinHive", "hub": "https://hub.example.com", "hive": "wasps"});
    send(&next, join).await;
    send(&next, json!({"type": "GiveConsent", "statement": CONSENT_STATEMENT_NUMBER})).await;
    let state = serde_json::to_value(next.get_state().await).unwrap();
    assert_eq!((&state["mode"], &state["reason"]), (&json!("Idle"), &Value::Null));
}

/// The relays the card of the Status page names.
async fn card(service: &ForagerService) -> Value {
    let state = serde_json::to_value(service.get_state().await).unwrap();
    state.get("not_started_again").cloned().unwrap_or(json!([]))
}

/// Ends the service and starts the next one.
async fn log_out(service: ForagerService, hive: &Arc<FakeHiveClient>, dir: &Path) -> ForagerService {
    service.shutdown_gracefully().await.unwrap();
    self::service(hive, dir).await
}

#[tokio::test]
async fn the_others_are_offered_beside_the_hives_own_relay() {
    let dir = tempfile::tempdir().unwrap();
    let hive = hivectl(dir.path());
    let next = after_a_logout(&hive, dir.path()).await;
    assert_eq!(card(&next).await, json!([]), "the reason says it while nothing runs");
    start(&next, &["bees"]).await;
    assert_eq!(card(&next).await, json!(["docs", "scan"]));
    assert_eq!(paused(&next).await, None, "the reason is that of bees");

    // One that is started, and one that is removed, is decided.
    start(&next, &["docs"]).await;
    assert_eq!(card(&next).await, json!(["scan"]));
    send(&next, json!({"type": "RemoveRelay", "name": "scan"})).await;
    assert_eq!(card(&next).await, json!([]));
}

#[tokio::test]
async fn the_hives_own_relay_that_goes_on_after_a_crash_does_not_hide_the_others() {
    let dir = tempfile::tempdir().unwrap();
    let hive = hivectl(dir.path());
    // Otherwise the end of docs is that of bees too.
    hive.set_named_relay_status("bees", hive.get_relay_status());
    killed(|| async { start(&service(&hive, dir.path()).await, &["bees", "docs"]).await });
    hive.relay_stop("docs").unwrap();
    let next = service(&hive, dir.path()).await;
    assert_eq!(running(&hive), ["bees"]);
    assert_eq!(card(&next).await, json!(["docs"]));

    // Neither the end of bees nor a logout is a decision about docs.
    send(&next, json!({"type": "Quit", "finish_first": false, "relay": "bees"})).await;
    assert_eq!(card(&next).await, json!(["docs"]));
    start(&next, &["bees"]).await;
    let last = log_out(next, &hive, dir.path()).await;
    let says = "Start again on the Status page starts bees and docs";
    assert_eq!(paused(&last).await.as_deref(), Some(says));
}

#[tokio::test]
async fn start_again_starts_the_others_and_leaves_what_runs_alone() {
    let dir = tempfile::tempdir().unwrap();
    let hive = hivectl(dir.path());
    let next = after_a_logout(&hive, dir.path()).await;
    start(&next, &["bees"]).await;
    let before = hive.relay_start_tools().len();
    send(&next, json!({"type": "ResumeLending"})).await;
    assert_eq!(running(&hive), ALL);
    assert_eq!(hive.relay_start_tools().len(), before + 2);
    assert_eq!(card(&next).await, json!([]));
}

/// While only an added relay runs, the hive's own is one of the others.
#[tokio::test]
async fn the_hives_own_relay_is_offered_beside_an_added_one() {
    let dir = tempfile::tempdir().unwrap();
    let hive = hivectl(dir.path());
    let next = after_a_logout(&hive, dir.path()).await;
    start(&next, &["scan"]).await;
    assert_eq!(card(&next).await, json!(["bees", "docs"]));
}

#[tokio::test]
async fn dismiss_and_stop_contributing_forget_the_others() {
    for (decision, runs) in [
        (json!({"type": "DismissNotStartedAgain"}), "bees"),
        (json!({"type": "DismissNotStartedAgain"}), "docs"),
        (json!({"type": "Quit", "finish_first": false}), "bees"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let hive = hivectl(dir.path());
        let next = after_a_logout(&hive, dir.path()).await;
        start(&next, &[runs]).await;
        assert_ne!(card(&next).await, json!([]));
        send(&next, decision.clone()).await;
        assert_eq!(card(&next).await, json!([]), "{decision}, {runs} runs");
        let stopped = running(&hive).is_empty();
        let last = log_out(next, &hive, dir.path()).await;
        let says = match runs {
            _ if stopped => None,
            "bees" => Some(OWN_ONLY),
            _ => Some("Start again on the Status page starts docs"),
        };
        assert_eq!(paused(&last).await.as_deref(), says, "{decision}, {runs} ran");
    }
}
