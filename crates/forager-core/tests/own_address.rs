//! Joining a hive by its own address, and an address without encryption, which
//! is connected to only once the contributor has accepted it for that hive.

use forager_core::hive::fake::FakeHiveClient;
use forager_core::hive::Hive;
use forager_core::join::CONSENT_STATEMENT_NUMBER;
use forager_core::protocol::{AuthToken, Command, Event};
use forager_core::service::state_machine::ServiceStateMachine;
use forager_core::service::ServiceCommand;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;
use tokio::sync::broadcast;

const HOME: &str = "ws://hive.home.example:3001/contribute";

/// Send `command` as the window writes it: the state after it, and what was
/// refused, as (code, text).
async fn send(sm: &mut ServiceStateMachine, command: Value) -> (Value, Option<(String, String)>) {
    let command: Command = serde_json::from_value(command.clone())
        .unwrap_or_else(|e| panic!("the service does not know the command {command}: {e}"));
    let events = sm.handle_command(ServiceCommand::from(command)).await.unwrap();
    let refused = events.into_iter().find_map(|event| match event {
        Event::Error { code, text } => Some((code, text)),
        _ => None,
    });
    (serde_json::to_value(sm.current_state()).unwrap(), refused)
}

/// A service that starts over the settings in `dir`, with everything set up.
async fn service(hive: &Arc<FakeHiveClient>, dir: &Path) -> ServiceStateMachine {
    let (tx, _rx) = broadcast::channel(16);
    let mut sm = ServiceStateMachine::new(AuthToken::new(), tx)
        .with_hive(hive.clone())
        .with_settings_file(dir.join("settings.json"));
    sm.finish_restore(hive.joined_hives()).await;
    let checks = json!({"container_runtime": "Ok", "hivectl": "Ok", "github_signin": "Ok", "claude_signin": "Ok"});
    send(&mut sm, json!({"type": "UpdateSetup", "checks": checks})).await;
    sm
}

fn join(address: &str) -> Value {
    json!({"type": "JoinHive", "hub": address, "address": address, "hive": "home"})
}

fn accept(address: &str) -> Value {
    json!({"type": "AcceptHttp", "hive": "home", "address": address})
}

fn agree() -> Value {
    json!({"type": "GiveConsent", "statement": CONSENT_STATEMENT_NUMBER})
}

fn code(refused: &Option<(String, String)>) -> Option<&str> {
    refused.as_ref().map(|(code, _)| code.as_str())
}

#[tokio::test]
async fn an_http_hive_is_joined_only_once_that_is_accepted() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    let mut sm = service(&hive, dir.path()).await;

    let (state, refused) = send(&mut sm, join(HOME)).await;
    let (refused_as, text) = refused.expect("the join is refused");
    assert_eq!(refused_as, "HTTP_NOT_ACCEPTED");
    assert!(text.contains("home") && text.contains("not encrypted"), "{text}");
    assert_eq!(state["hive"], Value::Null);
    assert_eq!(hive.join_calls(), 0, "nothing is sent before it is accepted");

    // Accepted for another address of the hive: still refused.
    send(&mut sm, accept("http://other.home.example:3001")).await;
    assert_eq!(code(&send(&mut sm, join(HOME)).await.1), Some("HTTP_NOT_ACCEPTED"));
    assert_eq!(hive.join_calls(), 0);

    // The two ways to write the address are one address.
    assert_eq!(send(&mut sm, accept("http://hive.home.example:3001/")).await.1, None);
    let (state, refused) = send(&mut sm, join(HOME)).await;
    assert_eq!(refused, None);
    assert_eq!(state["hive"]["hive_name"], "home");
    assert_eq!(state["http_unaccepted"], Value::Null);
}

#[tokio::test]
async fn an_encrypted_hive_needs_no_acceptance_and_this_computer_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    let mut sm = service(&hive, dir.path()).await;
    for here in ["ws://localhost:3001/contribute", "wss://127.0.0.1/contribute", "ws://[::1]:3001/contribute"] {
        send(&mut sm, accept(here)).await;
        let (_, refused) = send(&mut sm, join(here)).await;
        let (refused_as, text) = refused.unwrap_or_else(|| panic!("{here} is refused"));
        assert_eq!(refused_as, "ADDRESS_REFUSED");
        assert!(text.starts_with("Forager cannot use localhost here."), "{text}");
    }
    assert_eq!(hive.join_calls(), 0);
    assert_eq!(send(&mut sm, join("wss://hive.garden.example/contribute")).await.1, None);
}

#[tokio::test]
async fn an_http_hive_added_with_hivectl_starts_only_once_that_is_accepted() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    hive.add_joined_externally("home", HOME);
    let mut sm = service(&hive, dir.path()).await;
    let (state, _) = send(&mut sm, agree()).await;
    assert_eq!(state["http_unaccepted"], true);

    for start in [json!({"type": "Start"}), json!({"type": "Start", "relay": "second"})] {
        assert_eq!(code(&send(&mut sm, start).await.1), Some("HTTP_NOT_ACCEPTED"));
    }
    assert!(hive.relay_starts().is_empty());

    let (state, refused) = send(&mut sm, accept(HOME)).await;
    assert_eq!((refused, &state["http_unaccepted"]), (None, &Value::Null));
    assert_eq!(send(&mut sm, json!({"type": "Start"})).await.1, None);
    assert_eq!(hive.relay_starts().len(), 1);
}

/// hivectl adds a hive at localhost, and its relay would look for the hive
/// inside its own container. Only Pi's container has this computer's network.
#[tokio::test]
async fn a_hive_on_localhost_added_with_hivectl_is_not_started() {
    for here in ["ws://localhost:3001/contribute", "wss://127.0.0.1/contribute"] {
        let dir = tempfile::tempdir().unwrap();
        let hive = Arc::new(FakeHiveClient::new());
        hive.add_joined_externally("home", here);
        let mut sm = service(&hive, dir.path()).await;
        send(&mut sm, agree()).await;
        send(&mut sm, accept(here)).await;
        for start in [json!({"type": "Start"}), json!({"type": "Start", "relay": "second"})] {
            let (_, refused) = send(&mut sm, start).await;
            let (refused_as, text) = refused.unwrap_or_else(|| panic!("{here} is refused"));
            assert_eq!(refused_as, "ADDRESS_REFUSED");
            assert!(text.starts_with("Forager cannot use localhost here."), "{text}");
            assert!(text.contains("hivectl hives remove home"), "{text}");
        }
        assert!(hive.relay_starts().is_empty());

        send(&mut sm, json!({"type": "SetTool", "tool": "pi"})).await;
        send(&mut sm, agree()).await;
        assert_eq!(send(&mut sm, json!({"type": "Start"})).await.1, None);
        assert_eq!(hive.relay_starts().len(), 1);
    }
}

#[tokio::test]
async fn it_is_remembered_after_a_restart_until_the_address_changes() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    hive.add_joined_externally("home", HOME);
    let mut sm = service(&hive, dir.path()).await;
    send(&mut sm, agree()).await;
    send(&mut sm, accept(HOME)).await;

    let mut sm = service(&hive, dir.path()).await;
    assert_eq!(send(&mut sm, json!({"type": "Start"})).await.1, None);

    let moved = Arc::new(FakeHiveClient::new());
    moved.add_joined_externally("home", "http://hive.home.example:4001/contribute");
    let mut sm = service(&moved, dir.path()).await;
    assert_eq!(code(&send(&mut sm, json!({"type": "Start"})).await.1), Some("HTTP_NOT_ACCEPTED"));
    assert!(moved.relay_starts().is_empty());
}

/// hivectl asks the hive about a new relay, with the registration token.
#[tokio::test]
async fn a_relay_is_added_to_an_http_hive_only_once_that_is_accepted() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    hive.add_joined_externally("home", "wss://hive.home.example/contribute");
    let mut sm = service(&hive, dir.path()).await;
    let add = |name: &str| json!({"type": "AddRelay", "name": name, "model": "claude-opus-5-5", "effort": "high"});
    assert_eq!(send(&mut sm, add("first")).await.1, None);

    // Moved to an address without encryption with hivectl, while the service runs.
    hive.move_joined_externally("home", HOME);
    let (state, refused) = send(&mut sm, add("second")).await;
    assert_eq!(code(&refused), Some("HTTP_NOT_ACCEPTED"));
    assert_eq!(state["http_unaccepted"], true, "the window asks for it");
    assert_eq!(hive.relay_adds().len(), 1, "hivectl is not asked to add it");

    send(&mut sm, accept(HOME)).await;
    assert_eq!(send(&mut sm, add("second")).await.1, None);
    assert_eq!(hive.relay_adds().len(), 2);
}
