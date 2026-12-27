//! The consent statement says what a relay's container is and what goes on until
//! a stop, and who agreed to the first statement is asked again. The tests talk
//! to the service the way the window does, in the protocol's JSON.

use forager_core::hive::fake::FakeHiveClient;
use forager_core::join::{CONSENT_STATEMENT, CONSENT_STATEMENT_NUMBER};
use forager_core::protocol::{AuthToken, Command, Event};
use forager_core::reason::Reason;
use forager_core::service::socket::SocketConfig;
use forager_core::service::state_machine::ServiceStateMachine;
use forager_core::service::{ForagerService, ServiceCommand, ServiceOptions};
use forager_core::state::Mode;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;
use tokio::sync::broadcast;
use tokio::time::{sleep, timeout, Duration};

/// What somebody who agreed to the first statement has saved. Forager was
/// lending when the update stopped its service.
fn agreed_to_the_first() -> Value {
    json!({
        "start_at_login": true, "quota_reserve_percent": 35, "tool": "pi", "task_limits": {"pi": 3},
        "consent": {"statement": 1, "given_at": 1_798_000_000},
        "http_accepted": {"bees": "http://hub.example.com"},
        "relay_roles": {"bees": "reviewer"},
        "relay_models": {"bees/pi": {"model": "some/model", "effort": "high"}},
        "chosen_hive": "bees", "lending_for": "bees",
    })
}

fn read(dir: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(dir.join("settings.json")).unwrap()).unwrap()
}

/// Send `command` as the window writes it. The answer is the consent after it,
/// and the code of the error it was refused with, if it was.
async fn send(sm: &mut ServiceStateMachine, command: Value) -> (Value, Option<String>) {
    let command: Command = serde_json::from_value(command).unwrap();
    let events = sm.handle_command(ServiceCommand::from(command)).await.unwrap();
    let refused = events.into_iter().find_map(|event| match event {
        Event::Error { code, .. } => Some(code),
        _ => None,
    });
    let state = serde_json::to_value(sm.current_state()).unwrap();
    (state["setup"]["consent"].clone(), refused)
}

#[test]
fn the_statement_says_what_the_container_is_and_what_goes_on_until_a_stop() {
    assert_eq!(
        CONSENT_STATEMENT[0],
        "An AI agent will run commands on this computer, inside a container that Forager starts for each relay and its tasks share. It can use your network, but not your files, apart from what the relay needs."
    );
    assert_eq!(
        CONSENT_STATEMENT[1],
        "It opens and changes public pull requests and writes public comments on GitHub under your GitHub name. Anyone can see them, and they stay after you stop."
    );
    assert_eq!(
        CONSENT_STATEMENT[2],
        "Your GitHub and AI tool sign-ins stay on this computer. Forager and hivectl pass them to the relay's container and never send them to the hive."
    );
    assert_eq!(
        CONSENT_STATEMENT[3],
        "You can stop at any time: Stop contributing and Quit let the current task finish first, or hand all work back now. Pause holds the current task, and \"No new tasks\" finishes it and takes no new one. Until you stop, the agent may still repair pull requests that need it."
    );
    // `the_help_topic_quotes_the_statement` and
    // `getting_started_doc_quotes_the_consent_statement` read the documents.
}

#[tokio::test]
async fn who_agreed_to_the_first_statement_is_asked_again_and_keeps_every_setting() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("settings.json"), agreed_to_the_first().to_string()).unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    hive.add_joined_externally("bees", "http://hub.example.com");
    let (tx, _rx) = broadcast::channel(16);
    let mut sm = ServiceStateMachine::new(AuthToken::new(), tx)
        .with_hive(hive.clone())
        .with_settings_file(dir.path().join("settings.json"));
    let checks = json!({
        "container_runtime": "Ok", "hivectl": "Ok", "github_signin": "Ok", "claude_signin": "Ok",
    });
    send(&mut sm, json!({"type": "UpdateSetup", "checks": checks})).await;
    let joined = json!({"name": "bees", "hub": "http://hub.example.com", "active": true});
    sm.finish_restore(Ok(vec![serde_json::from_value(joined).unwrap()])).await;

    // The window asks for the agreement, and nothing is lent before it.
    assert_eq!(sm.current_state().reason, Some(Reason::consent_needed()));
    assert_eq!(sm.current_state().consent_given_at, None);
    let (_, refused) = send(&mut sm, json!({"type": "Start"})).await;
    assert_eq!(refused.as_deref(), Some("CONSENT_NEEDED"));
    // A window from before the update still shows the first statement.
    let (consent, refused) = send(&mut sm, json!({"type": "GiveConsent", "statement": 1})).await;
    assert_ne!(consent, "Ok");
    assert_eq!(refused.as_deref(), Some("CONSENT_CHANGED"));
    assert_eq!(hive.relay_start_calls(), 0);

    let give = json!({"type": "GiveConsent", "statement": CONSENT_STATEMENT_NUMBER});
    assert_eq!(send(&mut sm, give).await, (json!("Ok"), None));
    assert_eq!(sm.current_state().reason, Some(Reason::lending_paused_after_restart()));

    // Only the agreement is another one.
    let (mut saved, old) = (read(dir.path()), agreed_to_the_first());
    assert_eq!(saved["consent"]["statement"], CONSENT_STATEMENT_NUMBER);
    saved["consent"] = old["consent"].clone();
    for (name, value) in old.as_object().unwrap() {
        assert_eq!(&saved[name], value, "{name}");
    }

    assert_eq!(send(&mut sm, json!({"type": "Start"})).await, (json!("Ok"), None));
    assert_eq!(hive.relay_start_calls(), 1);
}

/// A relay that outlived its service, after a crash, is supervised again
/// without an agreement, because that begins no work. The next start needs it.
#[tokio::test]
async fn a_relay_that_still_runs_goes_on_and_is_not_started_again_without_the_agreement() {
    let dir = tempfile::tempdir().unwrap();
    let settings = dir.path().join("settings.json");
    let mut saved = agreed_to_the_first();
    saved.as_object_mut().unwrap().remove("tool");
    std::fs::write(&settings, saved.to_string()).unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    hive.add_joined_externally("bees", "http://hub.example.com");
    hive.set_active_profile("bees");
    hive.start_relay_externally("bees");

    let options = ServiceOptions { hive: Some(hive.clone()), settings_file: Some(settings) };
    let config = SocketConfig::in_dir(dir.path(), AuthToken::new());
    let service = ForagerService::start_with(config, options).await.unwrap();
    let state = timeout(Duration::from_secs(10), async {
        loop {
            let state = service.get_state().await;
            if state.relay.is_some() {
                return state;
            }
            sleep(Duration::from_millis(20)).await;
        }
    });
    let state = state.await.expect("the relay is supervised again");
    assert_ne!(state.mode, Mode::NeedsAttention, "{:?}", state.reason);
    assert_ne!(serde_json::to_value(&state).unwrap()["setup"]["consent"], "Ok");

    let checks = json!({
        "container_runtime": "Ok", "hivectl": "Ok", "github_signin": "Ok", "claude_signin": "Ok",
    });
    for command in [json!({"type": "UpdateSetup", "checks": checks}), json!({"type": "Quit", "finish_first": false})] {
        let command: Command = serde_json::from_value(command).unwrap();
        service.send_command(ServiceCommand::from(command)).await.unwrap();
    }
    let refused = service.send_command(ServiceCommand::Start).await.unwrap_err();
    assert!(refused.to_string().contains("CONSENT_NEEDED"), "{refused}");
    assert_eq!(hive.relay_start_calls(), 0);
    service.shutdown().await.unwrap();
}
