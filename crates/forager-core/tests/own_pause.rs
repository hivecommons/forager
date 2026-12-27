//! A relay reads what hivectl was asked every two seconds, so for a moment
//! after a resume its status still says "paused". Forager must not take that
//! for a pause of the contributor's, neither while it waits for the first usage
//! reading nor after Resume. A pause that is made or ended with hivectl in a
//! terminal counts like one made in Forager.

use forager_core::join::CONSENT_STATEMENT_NUMBER;
use forager_core::hive::fake::FakeHiveClient;
use forager_core::hive::{Hive, HiveError, RelayQuota, RelayStatus};
use forager_core::protocol::{AuthToken, Command, Event};
use forager_core::service::ServiceCommand;
use forager_core::service::relay::Relay;
use forager_core::service::state_machine::ServiceStateMachine;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::broadcast;

const OWN: &str = "bees";
const NAMED: &str = "bees-review";

/// hive's relay reads what hivectl was asked every two seconds.
fn hive() -> Arc<FakeHiveClient> {
    let hive = FakeHiveClient::new();
    hive.set_control_poll(Duration::from_secs(2));
    Arc::new(hive)
}

fn usage(left: Option<u8>) -> RelayQuota {
    RelayQuota { source: "automatic".into(), left_percent: left, ..RelayQuota::default() }
}

/// hive reads agy's usage every five minutes, so the first reading comes after
/// Forager has stopped waiting for it. The relay must then take tasks.
#[test]
fn an_agy_relay_takes_tasks_once_its_usage_is_read() {
    let hive = hive();
    hive.set_late_reading(Duration::from_secs(300), usage(Some(80)));
    let caps = hive.capabilities().unwrap();
    let (mut relay, _) =
        Relay::start_with_tool(&*hive, &caps, OWN, 20, None, "agy", None, None).unwrap();
    hive.wait(Duration::from_secs(15));
    relay.poll(&*hive).unwrap();
    assert_eq!(hive.get_relay_status().status, "draining", "held until the usage is known");

    let mut now = hive.get_relay_status();
    now.quota = Some(usage(Some(80)));
    hive.set_relay_status(now);
    relay.poll(&*hive).unwrap();
    hive.wait(Duration::from_secs(2));
    assert_eq!(hive.get_relay_status().status, "working", "the relay never takes a task");
    assert!(!relay.is_paused(), "nobody paused it");
}

/// The same for Claude Code when its first reading is late.
#[test]
fn a_relay_whose_first_reading_takes_nine_seconds_starts() {
    let hive = hive();
    hive.set_late_reading(Duration::from_secs(9), usage(Some(80)));
    let caps = hive.capabilities().unwrap();
    let started = Relay::start(&*hive, &caps, OWN, 20);
    let (relay, _) = started.unwrap_or_else(|reason| panic!("no start: {}", reason.code()));
    hive.wait(Duration::from_secs(2));
    assert_eq!(hive.get_relay_status().status, "working");
    assert!(!relay.is_paused(), "nobody paused it");
}

/// `hivectl relay resume` ends Forager's hold for the reserve with the pause, so
/// Forager has to hold the relay again.
#[test]
fn the_reserve_is_kept_after_a_pause_ended_in_a_terminal() {
    let hive = hive();
    let caps = hive.capabilities().unwrap();
    let (mut relay, _) = Relay::start(&*hive, &caps, OWN, 20).unwrap();
    let mut now = hive.get_relay_status();
    now.quota = Some(usage(Some(10)));
    hive.set_relay_status(now);
    relay.poll(&*hive).unwrap();
    hive.wait(Duration::from_secs(15));
    assert_eq!(hive.get_relay_status().status, "draining");
    relay.pause(&*hive).unwrap();

    hive.relay_resume(OWN).unwrap();
    hive.wait(Duration::from_secs(15));
    relay.poll(&*hive).unwrap();
    hive.wait(Duration::from_secs(2));
    assert_eq!(hive.get_relay_status().status, "draining", "it takes tasks below the reserve");
}

/// It ends "No new tasks" with the pause too, which the page still shows, so
/// Forager has to hold the relay again, and tries until hivectl does it.
#[test]
fn no_new_tasks_is_kept_after_a_pause_ended_in_a_terminal() {
    let hive = hive();
    let caps = hive.capabilities().unwrap();
    let (mut relay, _) = Relay::start(&*hive, &caps, OWN, 20).unwrap();
    relay.hold(&*hive).unwrap();
    hive.wait(Duration::from_secs(15));
    assert_eq!(hive.get_relay_status().status, "draining");
    hive.relay_pause(OWN).unwrap();
    relay.poll(&*hive).unwrap();
    assert!(relay.is_paused());

    hive.relay_resume(OWN).unwrap();
    hive.set_fail("relay_drain", HiveError::Other("not now".into()));
    hive.wait(Duration::from_secs(15));
    relay.poll(&*hive).unwrap();
    assert!(!relay.is_paused());
    hive.clear_fail("relay_drain");
    hive.wait(Duration::from_secs(15));
    relay.poll(&*hive).unwrap();
    hive.wait(Duration::from_secs(2));
    assert_eq!(hive.get_relay_status().status, "draining", "it takes new tasks");

    // Turning "No new tasks" off still ends it.
    relay.release(&*hive).unwrap();
    hive.wait(Duration::from_secs(15));
    relay.poll(&*hive).unwrap();
    hive.wait(Duration::from_secs(2));
    assert_eq!(hive.get_relay_status().status, "working");
}

/// The hold timer's clock, which a test moves.
type Now = Arc<Mutex<Instant>>;

/// Send `command` as the window writes it, and return the code of the error it
/// was refused with, if it was.
async fn send(sm: &mut ServiceStateMachine, command: Value) -> Option<String> {
    let command: Command = serde_json::from_value(command).unwrap();
    let events = sm.handle_command(ServiceCommand::from(command)).await.unwrap();
    events.into_iter().find_map(|event| match event {
        Event::Error { code, .. } => Some(code),
        _ => None,
    })
}

/// `command` for the relay `relay`: the hive's own is not named.
fn to(relay: &str, command: &str) -> Value {
    match relay {
        OWN => json!({"type": command}),
        _ => json!({"type": command, "relay": relay}),
    }
}

/// Have the relay `relay` say `word` with a task in work.
fn says(hive: &FakeHiveClient, relay: &str, word: &str) {
    let mut status = serde_json::to_value(hive.get_relay_status()).unwrap();
    status["status"] = json!(word);
    status["idle_reason"] = Value::Null;
    status["current_task"] = json!({
        "repository": "example/repo", "issue_or_pr": "7", "started_at": "2026-12-26T10:00:00Z",
    });
    let status: RelayStatus = serde_json::from_value(status).unwrap();
    hive.set_named_relay_status(relay, status);
}

/// Press Pause for `relay`.
async fn pause(sm: &mut ServiceStateMachine, relay: &str) {
    assert_eq!(send(sm, to(relay, "Pause")).await, None);
    assert_eq!(shown(sm, relay), "Paused");
}

/// A service whose relays `bees` and `bees-review` each work on a task.
async fn working(hive: &Arc<FakeHiveClient>, dir: &Path) -> (ServiceStateMachine, Now) {
    let now: Now = Arc::new(Mutex::new(Instant::now()));
    let read = now.clone();
    let (tx, _rx) = broadcast::channel(16);
    let mut sm = ServiceStateMachine::new(AuthToken::new(), tx)
        .with_hive(hive.clone())
        .with_settings_file(dir.join("settings.json"))
        .with_clock(Arc::new(move || *read.lock().unwrap()));
    for command in [
        json!({"type": "UpdateSetup", "checks": {
            "container_runtime": "Ok", "hivectl": "Ok", "github_signin": "Ok", "claude_signin": "Ok",
        }}),
        json!({"type": "JoinHive", "hub": "https://hub.example.com", "hive": OWN}),
        json!({"type": "GiveConsent", "statement": CONSENT_STATEMENT_NUMBER}),
        json!({"type": "Start"}),
        json!({"type": "AddRelay", "name": NAMED, "model": "claude-opus-5-5", "effort": "high"}),
        json!({"type": "Start", "relay": NAMED}),
    ] {
        assert_eq!(send(&mut sm, command.clone()).await, None, "{command}");
    }
    says(hive, OWN, "working");
    says(hive, NAMED, "working");
    later(hive, &mut sm).await;
    assert_eq!(shown(&sm, OWN), "Working");
    assert_eq!(shown(&sm, NAMED), "Working");
    (sm, now)
}

/// The next check on the relays, 15 seconds later.
async fn later(hive: &FakeHiveClient, sm: &mut ServiceStateMachine) -> Vec<Event> {
    hive.wait(Duration::from_secs(15));
    sm.poll_relay().await
}

/// `minutes` pass for the hold timer.
fn pass(now: &Now, minutes: u64) {
    *now.lock().unwrap() += Duration::from_secs(minutes * 60);
}

/// The mode the page shows for `relay`, or "gone" for one that was stopped.
fn shown(sm: &ServiceStateMachine, relay: &str) -> String {
    let state = serde_json::to_value(sm.current_state()).unwrap();
    let of = match relay {
        OWN => Some(&state),
        _ => state["relays"].as_array().and_then(|rows| rows.iter().find(|row| row["name"] == relay)),
    };
    of.and_then(|of| of["mode"].as_str()).unwrap_or("gone").to_string()
}

#[tokio::test]
async fn a_check_just_after_resume_does_not_bring_the_pause_back() {
    let dir = tempfile::tempdir().unwrap();
    let hive = hive();
    let (mut sm, now) = working(&hive, dir.path()).await;
    for relay in [OWN, NAMED] {
        pause(&mut sm, relay).await;
        assert_eq!(send(&mut sm, to(relay, "Resume")).await, None);
        // The relay has not read the resume yet and still says "paused".
        sm.poll_relay().await;
        assert_eq!(shown(&sm, relay), "Working", "{relay}, just after Resume");
        says(&hive, relay, "working");
        later(&hive, &mut sm).await;
        assert_eq!(shown(&sm, relay), "Working", "{relay}, 15 seconds after Resume");
        pass(&now, 26);
        later(&hive, &mut sm).await;
        assert_eq!(shown(&sm, relay), "Working", "{relay}, 26 minutes after Resume");
        assert_eq!(send(&mut sm, to(relay, "NoNewTasks")).await, None, "{relay}");
    }
}

/// "Finish the current task, then stop" continues a paused task. A check just
/// after it must not count that task as paused.
#[tokio::test]
async fn a_task_continued_for_a_stop_is_not_handed_back() {
    let dir = tempfile::tempdir().unwrap();
    let hive = hive();
    let (mut sm, now) = working(&hive, dir.path()).await;
    for relay in [NAMED, OWN] {
        pause(&mut sm, relay).await;
        let mut stop = to(relay, "Quit");
        stop["finish_first"] = json!(true);
        assert_eq!(send(&mut sm, stop).await, None);
        sm.poll_relay().await;
        says(&hive, relay, "draining");
        pass(&now, 26);
        let events = later(&hive, &mut sm).await;
        let notices = events.iter().filter(|event| matches!(event, Event::Notice { .. })).count();
        assert_eq!(notices, 0, "the running task of {relay} was handed back");
        assert_eq!(shown(&sm, relay), "Draining", "{relay}");
    }

    // "Keep contributing" then gives the relay back to work.
    assert_eq!(send(&mut sm, json!({"type": "KeepContributing"})).await, None);
    hive.wait(Duration::from_secs(2));
    assert_eq!(hive.get_relay_status().status, "working", "the relay never takes a task again");
}

/// A pause made in Forager and ended with `hivectl relay resume`.
#[tokio::test]
async fn a_pause_ended_in_a_terminal_is_over() {
    let dir = tempfile::tempdir().unwrap();
    let hive = hive();
    let (mut sm, now) = working(&hive, dir.path()).await;
    for relay in [OWN, NAMED] {
        pause(&mut sm, relay).await;
        later(&hive, &mut sm).await;
        says(&hive, relay, "working");
        later(&hive, &mut sm).await;
        assert_eq!(shown(&sm, relay), "Working", "{relay}");
        pass(&now, 26);
        later(&hive, &mut sm).await;
        assert_eq!(shown(&sm, relay), "Working", "{relay}, 26 minutes later");
    }
}

/// A status that cannot be read, or that says a pause was asked for and has not
/// begun, does not end a pause.
#[tokio::test]
async fn an_unclear_status_does_not_end_a_pause() {
    let dir = tempfile::tempdir().unwrap();
    let hive = hive();
    let (mut sm, _now) = working(&hive, dir.path()).await;
    pause(&mut sm, OWN).await;
    for (word, reason) in [("error", None), ("unknown", None), ("working", Some("pause_pending"))] {
        says(&hive, OWN, word);
        let mut status = hive.named_relay_status(OWN).unwrap();
        status.idle_reason = reason.map(str::to_string);
        hive.set_named_relay_status(OWN, status);
        later(&hive, &mut sm).await;
        assert_eq!(shown(&sm, OWN), "Paused", "{word}");
    }
}

/// A pause made with `hivectl relay pause` ends in time too, counted from when
/// Forager first saw it, not from an older pause.
#[tokio::test]
async fn a_pause_made_in_a_terminal_is_handed_back_in_time() {
    let dir = tempfile::tempdir().unwrap();
    let hive = hive();
    let (mut sm, now) = working(&hive, dir.path()).await;
    // An older pause of the hive's own relay, which was then stopped.
    pause(&mut sm, OWN).await;
    assert_eq!(send(&mut sm, json!({"type": "Quit", "relay": OWN, "finish_first": false})).await, None);
    pass(&now, 60);
    says(&hive, OWN, "working");
    assert_eq!(send(&mut sm, to(OWN, "Start")).await, None);
    for relay in [OWN, NAMED] {
        says(&hive, relay, "paused");
        later(&hive, &mut sm).await;
        assert_eq!(shown(&sm, relay), "Paused", "{relay}");
        pass(&now, 24);
        later(&hive, &mut sm).await;
        assert_eq!(shown(&sm, relay), "Paused", "{relay}, after 24 minutes");
        pass(&now, 2);
        let events = later(&hive, &mut sm).await;
        assert!(events.iter().any(|event| matches!(event, Event::Notice { .. })), "{relay}");
        assert_ne!(shown(&sm, relay), "Paused", "{relay}, after 26 minutes");
    }
}

/// The moment after a resume is short: a pause made in a terminal later than
/// that is one.
#[tokio::test]
async fn a_pause_made_in_a_terminal_after_a_resume_counts() {
    let dir = tempfile::tempdir().unwrap();
    let hive = hive();
    let (mut sm, _now) = working(&hive, dir.path()).await;
    for relay in [OWN, NAMED] {
        pause(&mut sm, relay).await;
        assert_eq!(send(&mut sm, to(relay, "Resume")).await, None);
        hive.wait(Duration::from_secs(5));
        says(&hive, relay, "paused");
        sm.poll_relay().await;
        assert_eq!(shown(&sm, relay), "Paused", "{relay}");
    }
}
