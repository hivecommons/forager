//! A relay Forager stops leaves one line in the log that says why. One test
//! in a file of its own: another test thread could otherwise be the first to
//! reach the log call, which can hide it from this test's subscriber.

use forager_core::hive::fake::FakeHiveClient;
use forager_core::hive::{Hive, HiveError, RelayQuota};
use forager_core::service::relay::Relay;
use std::sync::{Arc, Mutex};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Metadata, Subscriber};

/// A subscriber that keeps every event it sees as text, level first.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<String>>>);

struct Text<'a>(&'a mut String);

impl Visit for Text<'_> {
    fn record_debug(&mut self, _: &Field, value: &dyn std::fmt::Debug) {
        self.0.push_str(&format!(" {value:?}"));
    }
}

impl Subscriber for Captured {
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }
    fn record(&self, _: &Id, _: &Record<'_>) {}
    fn record_follows_from(&self, _: &Id, _: &Id) {}
    fn event(&self, event: &Event<'_>) {
        let mut line = event.metadata().level().to_string();
        event.record(&mut Text(&mut line));
        self.0.lock().unwrap().push(line);
    }
    fn enter(&self, _: &Id) {}
    fn exit(&self, _: &Id) {}
}

fn with_reading(fake: &FakeHiveClient, source: &str, left_percent: Option<u8>) {
    let mut status = fake.get_relay_status();
    status.quota = Some(RelayQuota {
        source: source.into(),
        left_percent,
        reserve_percent: None,
        ..RelayQuota::default()
    });
    fake.set_relay_status(status);
}

#[test]
fn a_relay_forager_stops_leaves_one_warning_that_says_why() {
    let captured = Captured::default();
    let _guard = tracing::subscriber::set_default(captured.clone());
    let stops = || {
        let mut lines = captured.0.lock().unwrap();
        let stops: Vec<String> =
            lines.iter().filter(|line| line.contains("stopping the relay")).cloned().collect();
        lines.clear();
        stops
    };

    // At start: no reading ever comes.
    let fake = FakeHiveClient::new();
    let capabilities = fake.capabilities().unwrap();
    with_reading(&fake, "automatic", None);
    Relay::start(&fake, &capabilities, "test-hive", 20).unwrap_err();
    assert_eq!(
        stops(),
        ["WARN stopping the relay test-hive: QUOTA_UNMEASURABLE (quota source automatic, left unknown, reserve 20%)"]
    );

    // At start: the relay does not run in a container.
    let fake = FakeHiveClient::new();
    let mut status = fake.get_relay_status();
    status.isolation = None;
    fake.set_relay_status(status);
    Relay::start(&fake, &capabilities, "test-hive", 20).unwrap_err();
    assert_eq!(
        stops(),
        ["WARN stopping the relay test-hive: RUNTIME_MISSING (quota source automatic, left 80%, reserve 20%)"]
    );

    // Later: the reserve is reached and the relay cannot be held. A source
    // that is none of hivectl's words is not repeated.
    let fake = FakeHiveClient::new();
    let (mut relay, _) = Relay::start(&fake, &capabilities, "test-hive", 20).unwrap();
    with_reading(&fake, "something else", Some(15));
    fake.set_fail("relay_drain", HiveError::Other("boom".into()));
    relay.poll(&fake).unwrap();
    assert_eq!(
        stops(),
        ["WARN stopping the relay test-hive: QUOTA_RESERVE_REACHED (quota source other, left 15%, reserve 20%)"]
    );

    // Later: a pause that reached the time limit is handed back.
    let fake = FakeHiveClient::new();
    let (mut relay, _) = Relay::start(&fake, &capabilities, "test-hive", 20).unwrap();
    relay.pause(&fake).unwrap();
    relay.hand_back(&fake);
    assert_eq!(
        stops(),
        ["WARN stopping the relay test-hive: HANDED_BACK (the paused task reached its time limit)"]
    );
}
