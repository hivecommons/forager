//! hivectl says why it has no reading of agy's usage. Forager says it too, in
//! place of one sentence for every case.

use forager_core::hive::Hive;
use forager_core::hive::fake::FakeHiveClient;
use forager_core::service::relay::{Poll, adopt_running};
use forager_core::state::Mode;
use serde_json::{Value, json};

/// The mode and the reason, text and action, of an agy relay whose status has
/// this `quota`. The relay is held each time.
fn shown(quota: Value, login_expired: bool) -> (String, String) {
    let hive = FakeHiveClient::new();
    hive.join("https://hub.example.com", "bees").unwrap();
    hive.start_relay_externally("bees");
    let mut status = serde_json::to_value(hive.get_relay_status()).unwrap();
    status["quota"] = quota;
    if login_expired {
        status["idle_reason"] = json!("login_expired");
    }
    hive.set_relay_status(serde_json::from_value(status).unwrap());
    let found = adopt_running(&hive, 20, None, "agy").unwrap().expect("the relay is adopted");
    assert_eq!(hive.get_relay_status().status, "draining", "it takes no task meanwhile");
    let reason = found.observation.reason.expect("a reason");
    (
        format!("{:?}", found.observation.mode),
        format!("{}. {}.", reason.text(), reason.action().unwrap_or_default()),
    )
}

fn no_reading(cause: &str) -> Value {
    json!({"source": "automatic", "left_percent": null, "state": "unknown", "cause": cause})
}

#[test]
fn agy_that_is_not_signed_in_is_said_to_be() {
    let said = "agy is not signed in. Follow the steps on the Status page.";
    let expected = ("NeedsAttention".to_string(), said.to_string());
    assert_eq!(shown(no_reading("no_credentials"), false), expected);
    assert_eq!(shown(no_reading("timeout"), true), expected, "its sign-in ended");
}

#[test]
fn the_wait_for_the_first_reading_is_no_error() {
    let said = "Waiting for agy's first usage reading, which can take about six minutes. There is nothing to do.";
    assert_eq!(
        shown(no_reading("awaiting_first_reading"), false),
        ("Idle".to_string(), said.to_string())
    );
}

/// hivectl says `error` when its own process for the relay has gone. That
/// needs somebody, whatever the usage waits for.
#[test]
fn a_relay_with_an_error_does_not_only_wait() {
    let hive = FakeHiveClient::new();
    hive.join("https://hub.example.com", "bees").unwrap();
    hive.start_relay_externally("bees");
    let mut relay = adopt_running(&hive, 20, None, "agy").unwrap().expect("adopted").relay;
    let mut status = serde_json::to_value(hive.get_relay_status()).unwrap();
    status["status"] = json!("error");
    status["idle_reason"] = json!("supervisor_dead");
    status["quota"] = no_reading("awaiting_first_reading");
    hive.set_relay_status(serde_json::from_value(status).unwrap());
    let Poll::Running(shown) = relay.poll(&hive).unwrap() else { panic!("the relay was stopped") };
    assert_eq!(shown.mode, Mode::NeedsAttention);
    let action = shown.reason.expect("a reason").action().unwrap_or_default().to_string();
    assert_ne!(action, "There is nothing to do");
}

#[test]
fn a_model_without_a_reading_is_not_a_missing_sign_in() {
    let mut quota = no_reading("no_window_for_model");
    quota["state"] = json!("available");
    let said = "Forager cannot read how much of this model's usage is left, so the relay takes no tasks. Choose a Gemini model for this relay.";
    assert_eq!(shown(quota, false), ("NeedsAttention".to_string(), said.to_string()));
}

/// Another cause, and a hivectl before 6.434.0, which names none.
#[test]
fn without_a_cause_that_tells_it_stays_open_which_it_is() {
    let said = "Waiting for agy: its sign-in, or its first usage reading. Follow the steps on the Status page.";
    let expected = ("NeedsAttention".to_string(), said.to_string());
    for quota in [no_reading("timeout"), json!({"source": "automatic"}), Value::Null] {
        assert_eq!(shown(quota.clone(), false), expected, "{quota}");
    }
}
