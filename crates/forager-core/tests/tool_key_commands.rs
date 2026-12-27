//! Saving and removing an API key of an AI tool, the way the window asks for it:
//! in the protocol's JSON. Only the password store gets the key.
#![cfg(unix)]

use forager_core::hive::hivectl::HivectlClient;
use forager_core::keys::{FakeSecretStore, Secret, SecretStore, ToolKeys};
use forager_core::protocol::{AuthToken, Command, Event, EventExt};
use forager_core::service::state_machine::ServiceStateMachine;
use forager_core::service::ServiceCommand;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Metadata, Subscriber};

/// Made up.
const KEY: &str = "made-up-key-0123456789";
const NAME: &str = "OPENROUTER_API_KEY";

/// Keeps every log line, of every level.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<String>>);

impl Visit for Captured {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.lock().unwrap().push_str(&format!("{}={value:?}\n", field.name()));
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
    fn event(&self, event: &tracing::Event<'_>) {
        event.record(&mut self.clone());
    }
    fn enter(&self, _: &Id) {}
    fn exit(&self, _: &Id) {}
}

async fn send(sm: &mut ServiceStateMachine, command: Value) -> Vec<Event> {
    let command: Command = serde_json::from_value(command.clone())
        .unwrap_or_else(|e| panic!("the service does not know this command: {e}"));
    sm.handle_command(ServiceCommand::from(command)).await.unwrap()
}

/// The window asks the service to keep a key and to forget it. The state says
/// which tools have one; the key is in no event, log line or file.
#[tokio::test]
async fn the_state_says_only_that_a_key_is_saved() {
    let captured = Captured::default();
    let _guard = tracing::subscriber::set_default(captured.clone());
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(FakeSecretStore::default());
    let keys = Arc::new(ToolKeys::new(store.clone(), dir.path().join("tool-keys.json")));
    let shown = |sm: &ServiceStateMachine| serde_json::to_value(sm.current_state()).unwrap();
    let client = || {
        Arc::new(
            HivectlClient::lazy(Some("/nonexistent/hivectl".into()))
                .with_tool_keys(keys.clone()),
        )
    };
    let machine = || {
        ServiceStateMachine::new(AuthToken::new(), broadcast::channel(16).0)
            .with_hive(client())
            .with_settings_file(dir.path().join("settings.json"))
    };
    let mut sm = machine();
    let set = json!({"type": "SetToolKey", "tool": "made-up", "name": NAME, "key": KEY});
    let mut sent = send(&mut sm, set.clone()).await;
    assert_eq!(shown(&sm)["tool_keys"], json!({"made-up": [NAME]}));
    assert_eq!(store.get("made-up", NAME), Ok(Some(Secret::new(KEY))));

    // A service started later knows it without asking the store.
    store.set_broken(true);
    let mut sm = machine();
    assert_eq!(shown(&sm)["tool_keys"], json!({"made-up": [NAME]}));
    let refused = send(&mut sm, set).await;
    assert!(
        matches!(&refused[0], Event::Error { code, .. } if code == "TOOL_KEY"),
        "{refused:?}"
    );
    sent.extend(refused);
    store.set_broken(false);
    let remove = json!({"type": "RemoveToolKey", "tool": "made-up", "name": NAME});
    sent.extend(send(&mut sm, remove).await);
    assert_eq!(shown(&sm).get("tool_keys"), None);
    assert_eq!(store.get("made-up", NAME), Ok(None));

    for event in &sent {
        let line = event.to_line().unwrap();
        assert!(!line.contains(KEY) && !format!("{event:?}").contains(KEY), "{line}");
    }
    let log = captured.0.lock().unwrap().clone();
    assert!(log.contains("SetToolKey") && !log.contains(KEY), "{log}");
    for file in std::fs::read_dir(dir.path()).unwrap() {
        let path = file.unwrap().path();
        assert!(!std::fs::read_to_string(&path).unwrap().contains(KEY), "{}", path.display());
    }
}
