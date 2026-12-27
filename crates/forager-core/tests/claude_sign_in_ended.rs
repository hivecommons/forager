//! A relay's container has Claude Code's access only, which ends after some
//! hours and is renewed by Claude Code on this computer. What is said then has
//! to lead there. The stand-in answers what hivectl answers.

use forager_core::hive::Hive;
use forager_core::hive::fake::FakeHiveClient;
use forager_core::service::relay::{Poll, Relay, adopt_running};
use serde_json::{Value, json};

/// What hivectl says about a relay that has no task.
fn says(hive: &FakeHiveClient, state: &str, reason: &str, quota: Value) {
    let mut status = serde_json::to_value(hive.get_relay_status()).unwrap();
    status["status"] = json!(state);
    status["idle_reason"] = json!(reason);
    status["login"] = json!(if reason == "login_expired" { "claude" } else { "" });
    status["quota"] = quota;
    hive.set_relay_status(serde_json::from_value(status).unwrap());
}

fn left(percent: u8) -> Value {
    json!({"source": "automatic", "left_percent": percent, "reserve_percent": 20, "state": "available"})
}

fn no_reading(cause: &str) -> Value {
    json!({"source": "automatic", "left_percent": null, "state": "unknown", "cause": cause})
}

/// A relay of `tool` that waits for a task.
fn waiting(hive: &FakeHiveClient, tool: &str) -> Relay {
    hive.join("https://hub.example.com", "bees").unwrap();
    hive.start_relay_externally("bees");
    says(hive, "idle", "no_work", left(80));
    adopt_running(hive, 20, None, tool).unwrap().expect("the relay is adopted").relay
}

/// The reason after a check on the relay: its code, text and action.
fn checked(relay: &mut Relay, hive: &FakeHiveClient) -> String {
    match relay.poll(hive).unwrap() {
        Poll::Running(observation) => {
            let reason = observation.reason.expect("a reason");
            format!("{}: {}. {}", reason.code(), reason.text(), reason.action().unwrap_or_default())
        }
        Poll::Stopped { reason, .. } => panic!("the relay was stopped: {reason:?}"),
    }
}

/// Without a reading Forager holds the relay, and hivectl then names that hold
/// and not the sign-in.
#[test]
fn an_expired_sign_in_stays_the_reason_while_the_relay_is_held() {
    let expected = "LOGIN_EXPIRED: Claude Code login expired. Sign in to Claude Code again from the app";
    let hive = FakeHiveClient::new();
    let mut relay = waiting(&hive, "claude");
    says(&hive, "held", "login_expired", no_reading("probe_failed"));
    assert_eq!(checked(&mut relay, &hive), expected);
    for _ in 0..2 {
        says(&hive, "idle", "drained", no_reading("probe_failed"));
        assert_eq!(checked(&mut relay, &hive), expected);
    }

    // The sign-in was renewed, so there is a reading, and the relay goes on.
    says(&hive, "idle", "drained", left(80));
    relay.poll(&hive).unwrap();
    says(&hive, "idle", "no_work", left(80));
    assert!(checked(&mut relay, &hive).starts_with("NO_WORK"));

    // Another time without a reading is not about that sign-in.
    says(&hive, "idle", "no_work", no_reading("timeout"));
    assert!(checked(&mut relay, &hive).starts_with("QUOTA_UNMEASURABLE"));
}

#[test]
fn a_reading_that_failed_leads_to_claude_code_on_this_computer() {
    let hive = FakeHiveClient::new();
    let mut relay = waiting(&hive, "claude");
    says(&hive, "idle", "no_work", no_reading("probe_failed"));
    assert_eq!(
        checked(&mut relay, &hive),
        "QUOTA_UNMEASURABLE: Cannot measure quota; not starting work. Claude Code's sign-in may have run out. \
         Start claude once on this computer; Forager then goes on by itself"
    );
}

/// Another cause has nothing to do with the sign-in, and another tool is not
/// renewed by starting claude.
#[test]
fn what_is_said_for_other_causes_and_tools_stays() {
    for (tool, cause) in [("claude", "timeout"), ("claude", "rate_limited"), ("codex", "probe_failed")] {
        let hive = FakeHiveClient::new();
        let mut relay = waiting(&hive, tool);
        says(&hive, "idle", "no_work", no_reading(cause));
        let said = checked(&mut relay, &hive);
        assert!(said.starts_with("QUOTA_UNMEASURABLE") && !said.contains("Start claude"), "{tool}, {cause}: {said}");
    }
}
