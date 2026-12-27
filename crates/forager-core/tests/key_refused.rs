//! An AI tool with an API key in Preferences, whose server refuses the key.
//! hive reports that as an expired sign-in, and hivectl names the program such
//! a tool runs, which is not the tool.
#![cfg(unix)]

use forager_core::hive::fake::FakeHiveClient;
use forager_core::hive::hivectl::HivectlClient;
use forager_core::hive::{Hive, RelayModel};
use forager_core::join::CONSENT_STATEMENT_NUMBER;
use forager_core::keys::{FakeSecretStore, ToolKeys};
use forager_core::protocol::{AuthToken, Command};
use forager_core::reason::{LoginType, Reason};
use forager_core::service::notify::{is_login_notice, notification_body, LoginExpiryNotifier};
use forager_core::service::state_machine::ServiceStateMachine;
use forager_core::service::ServiceCommand;
use forager_core::tools::{Address, SignIn, TOOLS};
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast;

async fn send(sm: &mut ServiceStateMachine, command: Value) {
    let command: Command = serde_json::from_value(command).unwrap();
    sm.handle_command(ServiceCommand::from(command)).await.unwrap();
}

/// What the window gets once the server of `tool` has refused the key: Claude
/// Code asks for a sign-in then, and hive reports that.
async fn refused(tool: &str, key: &str, own_server: bool) -> Value {
    let dir = tempfile::tempdir().unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    let store = Arc::new(FakeSecretStore::default());
    hive.set_tool_keys(Arc::new(ToolKeys::new(store, dir.path().join("tool-keys.json"))));
    let mut sm = ServiceStateMachine::new(AuthToken::new(), broadcast::channel(16).0)
        .with_hive(hive.clone())
        .with_settings_file(dir.path().join("settings.json"));
    let checks = json!({
        "container_runtime": "Ok", "hivectl": "Ok", "github_signin": "Ok",
        "claude_signin": {"Missing": {"fix": "Sign in."}},
    });
    send(&mut sm, json!({"type": "UpdateSetup", "checks": checks})).await;
    send(&mut sm, json!({"type": "JoinHive", "hub": "https://hub.example.com", "hive": "bees"})).await;
    send(&mut sm, json!({"type": "SetTool", "tool": tool})).await;
    send(&mut sm, json!({"type": "GiveConsent", "statement": CONSENT_STATEMENT_NUMBER})).await;
    if own_server {
        let address = "https://ai.example";
        send(&mut sm, json!({"type": "SetToolAddress", "tool": tool, "address": address})).await;
    }
    send(&mut sm, json!({"type": "SetToolKey", "tool": tool, "name": key, "key": "made-up"})).await;
    send(&mut sm, json!({"type": "Start"})).await;
    assert!(hive.is_relay_started(), "{tool} did not start");

    let mut status = serde_json::to_value(hive.get_relay_status()).unwrap();
    status["status"] = json!("held");
    status["idle_reason"] = json!("login_expired");
    status["login"] = json!("ai_tool");
    hive.set_relay_status(serde_json::from_value(status).unwrap());
    sm.poll_relay().await;
    serde_json::to_value(sm.current_state()).unwrap()
}

/// There is nothing to sign in to for such a tool, least of all Claude Code.
/// Every tool with a key in Preferences is tried.
#[tokio::test]
async fn a_refused_key_is_named_and_no_sign_in_is_asked_for() {
    let mut tried = 0;
    for tool in TOOLS {
        let SignIn::Preferences { key, address } = &tool.sign_in else {
            continue;
        };
        let state = refused(tool.name, key.name, *address == Address::Asked).await;
        assert_eq!(state["mode"], "NeedsAttention", "{}", tool.name);
        assert_eq!(
            state["reason"],
            json!({"ToolKeyRefused": {
                "action": "Enter a working one in Preferences, then stop the relay and start it again",
            }}),
            "{}",
            tool.name
        );
        tried += 1;
    }
    assert!(tried >= 2, "only {tried} tools have a key");
}

/// The desktop notification names the key too, and comes once.
#[tokio::test]
async fn a_refused_key_is_notified_once() {
    let reason = refused("openrouter", "ANTHROPIC_API_KEY", false).await["reason"].clone();
    let reason: Reason = serde_json::from_value(reason).unwrap();
    let mut notifier = LoginExpiryNotifier::default();
    let notice = notifier.observe(Some(&reason)).expect("a refused key notifies");
    assert!(is_login_notice(&notice), "{notice}");
    assert_eq!(
        notification_body(&notice),
        "the AI server refused the API key. Enter a working one in Preferences, then stop the relay \
         and start it again."
    );
    assert_eq!(notifier.observe(Some(&reason)), None);
    // GitHub's sign-in is another thing to do.
    assert!(notifier.observe(Some(&Reason::login_expired(LoginType::Github))).is_some());
    assert!(notifier.observe(Some(&reason)).is_some());
}

/// hivectl looks for `claude` when a relay of OpenRouter or LiteLLM is added.
/// "Install litellm" would change nothing.
#[test]
fn add_a_relay_names_the_program_that_is_missing() {
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("hivectl");
    let script = r#"#!/bin/sh
case "$1 $2" in
"backends check") echo "Error: backend $3: claude not found on PATH" >&2; exit 1 ;;
esac
"#;
    std::fs::write(&program, script).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    // A forking test thread can make exec fail briefly with "text file busy".
    for _ in 0..500 {
        if std::process::Command::new(&program).status().is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let client = HivectlClient::lazy(Some(program.display().to_string()));
    let model = RelayModel { model: "anthropic/claude-sonnet-5.6", effort: "high" };
    let refused = client.hive_add_relay("bees", "docs", "openrouter", model).unwrap_err().to_string();
    assert!(refused.contains("it did not find claude. Install it"), "{refused}");
}
