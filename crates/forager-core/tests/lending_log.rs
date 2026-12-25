//! Each change of what a relay is doing, or of why it is not working, leaves
//! one line in the log, and a change that leaves both as they were leaves
//! none. One test in a file of its own: another test thread could otherwise
//! be the first to reach the log call, which can hide it from this test's
//! subscriber.

use forager_core::hive::fake::FakeHiveClient;
use forager_core::protocol::{AuthToken, Command};
use forager_core::service::client::{ServiceClient, send_command_in};
use forager_core::service::socket::SocketConfig;
use forager_core::service::{ForagerService, ServiceOptions};
use std::sync::{Arc, Mutex};
use tokio::time::{Duration, timeout};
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
async fn a_change_of_mode_or_reason_leaves_one_line() {
    let captured = Captured::default();
    let _guard = tracing::subscriber::set_default(captured.clone());
    let changes = || {
        let mut lines = captured.0.lock().unwrap();
        let changes: Vec<String> = lines
            .iter()
            .filter(|line| line.starts_with("INFO lending: "))
            .cloned()
            .collect();
        lines.clear();
        changes
    };

    // A relay an earlier service left running, for the service to adopt.
    let hive = Arc::new(FakeHiveClient::new());
    hive.add_joined_externally("bees", "https://hub.example.com");
    hive.set_active_profile("bees");
    hive.start_relay_externally("bees");

    let dir = tempfile::tempdir().unwrap();
    let options = ServiceOptions {
        hive: Some(hive),
        ..ServiceOptions::default()
    };
    let service =
        ForagerService::start_with(SocketConfig::in_dir(dir.path(), AuthToken::new()), options)
            .await
            .unwrap();
    let mut client = ServiceClient::connect(dir.path()).await.unwrap();
    timeout(Duration::from_secs(10), async {
        while client.state().relay.is_none() {
            client
                .next_event()
                .await
                .unwrap()
                .expect("the service ended");
        }
    })
    .await
    .expect("the service did not adopt the relay");
    changes();

    let pause = || Command::Pause { relay: None };
    let paused = send_command_in(dir.path(), pause()).await.unwrap();
    assert_eq!(
        paused.reason.as_ref().map(|reason| reason.code()),
        Some("PAUSED")
    );
    assert_eq!(changes(), ["INFO lending: mode Paused, reason PAUSED"]);

    send_command_in(dir.path(), pause()).await.unwrap();
    assert_eq!(changes(), Vec::<String>::new());

    service.shutdown_gracefully().await.unwrap();
}
