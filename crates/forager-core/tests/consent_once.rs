//! The contributor agrees to the consent statement once. The tests talk to the
//! service the way the window does, in the protocol's JSON.

use forager_core::hive::fake::FakeHiveClient;
use forager_core::join::{CONSENT_CONFIRMATION, CONSENT_STATEMENT, CONSENT_STATEMENT_NUMBER};
use forager_core::protocol::{AuthToken, Command, Event};
use forager_core::service::state_machine::ServiceStateMachine;
use forager_core::reason::Reason;
use forager_core::service::ServiceCommand;
use forager_core::state::Mode;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;
use tokio::sync::broadcast;

/// A service that keeps its settings in `dir`, with every setup check passed.
async fn service(dir: &Path) -> ServiceStateMachine {
    let (tx, _rx) = broadcast::channel(16);
    let mut sm = ServiceStateMachine::new(AuthToken::new(), tx)
        .with_hive(Arc::new(FakeHiveClient::new()))
        .with_settings_file(dir.join("settings.json"));
    let checks = json!({
        "container_runtime": "Ok", "hivectl": "Ok", "github_signin": "Ok", "claude_signin": "Ok",
    });
    send(&mut sm, json!({"type": "UpdateSetup", "checks": checks})).await;
    sm
}

/// Send `command` as the window writes it. The answer is the consent after it,
/// and the code of the error it was refused with, if it was.
async fn send(sm: &mut ServiceStateMachine, command: Value) -> (Value, Option<String>) {
    let command: Command = serde_json::from_value(command.clone())
        .unwrap_or_else(|e| panic!("the service does not know the command {command}: {e}"));
    let events = sm.handle_command(ServiceCommand::from(command)).await.unwrap();
    let refused = events.into_iter().find_map(|event| match event {
        Event::Error { code, .. } => Some(code),
        _ => None,
    });
    let state = serde_json::to_value(sm.current_state()).unwrap();
    (state["setup"]["consent"].clone(), refused)
}

fn join(hive: &str) -> Value {
    json!({"type": "JoinHive", "hub": "https://hub.example.com", "hive": hive})
}

#[tokio::test]
async fn one_agreement_before_the_first_hive_covers_every_hive_and_tool() {
    let dir = tempfile::tempdir().unwrap();
    let mut sm = service(dir.path()).await;
    let (consent, refused) = send(&mut sm, json!({"type": "GiveConsent", "statement": CONSENT_STATEMENT_NUMBER})).await;
    assert_eq!((consent, refused), (json!("Ok"), None));

    for command in [
        join("bees"),
        join("wasps"),
        json!({"type": "SetTool", "tool": "agy"}),
        json!({"type": "Start"}),
    ] {
        let (consent, refused) = send(&mut sm, command.clone()).await;
        assert_eq!((consent, refused), (json!("Ok"), None), "{command}");
    }

    // The next service knows it before any hive is read.
    let mut next = service(dir.path()).await;
    let (consent, _) = send(&mut next, json!({"type": "SetTool", "tool": "claude"})).await;
    assert_eq!(consent, "Ok");
}

#[tokio::test]
async fn an_agreement_for_one_hive_from_an_earlier_version_is_asked_for_again() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("settings.json");
    let old = r#"{"start_at_login":false,"quota_reserve_percent":20,"consent_records":{"bees/claude":true}}"#;
    std::fs::write(&file, old).unwrap();

    let mut sm = service(dir.path()).await;
    let (consent, refused) = send(&mut sm, join("bees")).await;
    assert_eq!(refused, None);
    assert_ne!(consent, "Ok");
    let (_, refused) = send(&mut sm, json!({"type": "Start"})).await;
    assert_eq!(refused.as_deref(), Some("CONSENT_NEEDED"));

    // The old record stays for going back to that version.
    send(&mut sm, json!({"type": "GiveConsent", "statement": CONSENT_STATEMENT_NUMBER})).await;
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(saved["consent"]["statement"], CONSENT_STATEMENT_NUMBER);
    assert_eq!(saved["consent_records"]["bees/claude"], true);
}

/// An update to this version stops a relay that was running, and the old
/// agreement no longer counts. The contributor is told both.
#[tokio::test]
async fn lending_that_an_update_interrupted_asks_for_the_agreement_and_then_to_resume() {
    let dir = tempfile::tempdir().unwrap();
    let old = r#"{"start_at_login":false,"quota_reserve_percent":20,"consent_records":{"bees/claude":true},"lending_for":"bees"}"#;
    std::fs::write(dir.path().join("settings.json"), old).unwrap();

    let mut sm = service(dir.path()).await;
    let joined = serde_json::from_value(json!({"name": "bees", "active": true})).unwrap();
    sm.finish_restore(Ok(vec![joined])).await;
    assert_eq!(sm.current_state().mode, Mode::NeedsAttention);
    assert_eq!(sm.current_state().reason, Some(Reason::consent_needed()));

    send(&mut sm, json!({"type": "GiveConsent", "statement": CONSENT_STATEMENT_NUMBER})).await;
    assert_eq!(sm.current_state().mode, Mode::NeedsAttention);
    let paused = Reason::lending_paused_after_restart();
    assert_eq!(sm.current_state().reason, Some(paused));
}

#[tokio::test]
async fn an_agreement_that_cannot_be_saved_is_not_written_by_a_later_save() {
    let dir = tempfile::tempdir().unwrap();
    let mut sm = service(dir.path()).await;
    // Settings are written through this name, so a directory there stops it.
    let blocker = dir.path().join("settings.json.tmp");
    std::fs::create_dir(&blocker).unwrap();

    let give = serde_json::from_value::<Command>(json!({"type": "GiveConsent", "statement": CONSENT_STATEMENT_NUMBER}));
    let given = sm.handle_command(ServiceCommand::from(give.unwrap())).await;
    assert!(given.is_err());
    assert_ne!(serde_json::to_value(sm.current_state()).unwrap()["setup"]["consent"], "Ok");

    // Something else is saved once the file can be written again.
    std::fs::remove_dir(&blocker).unwrap();
    send(&mut sm, json!({"type": "SetTool", "tool": "agy"})).await;

    let mut next = service(dir.path()).await;
    let (consent, _) = send(&mut next, json!({"type": "SetTool", "tool": "claude"})).await;
    assert_ne!(consent, "Ok");
}

#[tokio::test]
async fn the_state_says_when_the_contributor_agreed() {
    let dir = tempfile::tempdir().unwrap();
    let given_at = |sm: &ServiceStateMachine| {
        serde_json::to_value(sm.current_state()).unwrap()["consent_given_at"].clone()
    };
    let mut sm = service(dir.path()).await.with_wall_clock(Arc::new(|| 1_798_000_000));
    assert_eq!(given_at(&sm), Value::Null);
    send(&mut sm, json!({"type": "GiveConsent", "statement": CONSENT_STATEMENT_NUMBER})).await;
    assert_eq!(given_at(&sm), 1_798_000_000);

    // The next service has it from the settings.
    assert_eq!(given_at(&service(dir.path()).await), 1_798_000_000);

    // An agreement to another statement is not one to this.
    let file = dir.path().join("settings.json");
    let mut saved: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    saved["consent"]["statement"] = json!(0);
    std::fs::write(&file, saved.to_string()).unwrap();
    assert_eq!(given_at(&service(dir.path()).await), Value::Null);
}

#[test]
fn the_help_topic_quotes_the_statement() {
    let file = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/what-you-agreed-to.md");
    let topic = std::fs::read_to_string(file).expect("docs/what-you-agreed-to.md is there");
    for text in CONSENT_STATEMENT.into_iter().chain([CONSENT_CONFIRMATION]) {
        assert!(topic.contains(text), "docs/what-you-agreed-to.md does not quote {text:?}");
    }
}
