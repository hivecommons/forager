//! A failed join and a refused start each leave one line in the log. One test
//! in a file of its own: another test thread could otherwise be the first to
//! reach the log call, which can hide it from this test's subscriber.

use forager_core::hive::HiveError;
use forager_core::protocol::AuthToken;
use forager_core::reason::Reason;
use forager_core::service::state_machine::ServiceStateMachine;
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

#[tokio::test]
async fn a_failed_join_and_a_refused_start_each_leave_one_warning() {
    let captured = Captured::default();
    let _guard = tracing::subscriber::set_default(captured.clone());
    let lines = || std::mem::take(&mut *captured.0.lock().unwrap());
    let (shutdown, _) = tokio::sync::broadcast::channel(1);
    let mut sm = ServiceStateMachine::new(AuthToken::new(), shutdown);
    lines();

    // The error is logged the way the window's JOIN_FAILED text shows it,
    // `HiveError::Other`'s Display prefix and all.
    let failed = HiveError::Other("hub said no".into());
    sm.finish_join("test-hive".into(), Some(Err(failed))).await;
    assert_eq!(lines(), ["WARN could not join the hive: other: hub said no"]);

    // Built by concatenation so the source does not look like a credential.
    let token = concat!("ghp_", "aBcDeFgHiJkLmNoPqRsTuVwXyZ0123456789");
    let failed = HiveError::Other(format!("hub echoed {token}"));
    sm.finish_join("test-hive".into(), Some(Err(failed))).await;
    let withheld = lines();
    // No message here: a failure must not print the token.
    assert!(
        withheld == ["WARN could not join the hive: the error carries a token and is withheld"]
    );

    sm.finish_start(Ok(Err(Reason::hive_too_old()))).await;
    assert_eq!(lines(), ["WARN relay start refused: HIVE_TOO_OLD"]);

    sm.abort_start("NOT_A_RELAY", "not a relay".into());
    assert_eq!(lines(), ["WARN relay start refused: NOT_A_RELAY"]);
}
