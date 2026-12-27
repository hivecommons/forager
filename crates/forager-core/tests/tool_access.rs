//! AI tools that are given a key in Preferences, in place of a sign-in. The tests talk to the service the way the window
//! does, in the protocol's JSON.
#![cfg(unix)]

use forager_core::hive::fake::FakeHiveClient;
use forager_core::hive::hivectl::HivectlClient;
use forager_core::hive::Hive;
use forager_core::keys::{FakeSecretStore, ToolKeys};
use forager_core::protocol::{AuthToken, Command, Event};
use forager_core::service::state_machine::ServiceStateMachine;
use forager_core::service::ServiceCommand;
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast;

/// Made up.
const KEY: &str = "made-up-key-0123456789";

fn keys(store: &Arc<FakeSecretStore>, dir: &Path) -> Arc<ToolKeys> {
    Arc::new(ToolKeys::new(store.clone(), dir.join("tool-keys.json")))
}

/// What a relay start of `tool` hands hivectl: its AI tool, the address, the
/// key and the usage guard. The stand-in writes them down and starts nothing.
fn handed_on(tool: &str, store: &Arc<FakeSecretStore>, dir: &Path) -> String {
    let program = dir.join("hivectl");
    let script = r#"#!/bin/sh
case "$1 $2" in
"hives list") echo '[]' ;;
"version -o") cat "$0.version" ;;
"relay start") echo "$AGENT_BACKEND ${HIVE_LITELLM_ENDPOINT-none} ${ANTHROPIC_API_KEY-none} $HIVE_CONTRIBUTOR_QUOTA_GUARD" > "$0.start" ;;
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
    let client = HivectlClient::lazy(Some(program.display().to_string())).with_tool_keys(keys(store, dir));
    client.relay_start_with_tool("bees", 20, None, tool, None, Some(3)).unwrap();
    std::fs::read_to_string(dir.join("hivectl.start")).unwrap()
}

/// A service with its files in `dir`, every setup check passed but Claude
/// Code's sign-in, that works for the hive `bees`.
async fn service(
    hive: &Arc<FakeHiveClient>,
    store: &Arc<FakeSecretStore>,
    dir: &Path,
) -> ServiceStateMachine {
    hive.set_tool_keys(keys(store, dir));
    let mut sm = ServiceStateMachine::new(AuthToken::new(), broadcast::channel(16).0)
        .with_hive(hive.clone())
        .with_settings_file(dir.join("settings.json"));
    let checks = json!({
        "container_runtime": "Ok", "hivectl": "Ok", "github_signin": "Ok",
        "claude_signin": {"Missing": {"fix": "Sign in."}},
    });
    send(&mut sm, json!({"type": "UpdateSetup", "checks": checks})).await;
    let join = json!({"type": "JoinHive", "hub": "https://hub.example.com", "hive": "bees"});
    assert_eq!(send(&mut sm, join).await.1, None);
    sm
}

/// Send `command` as the window writes it. The answer is the state after it,
/// and the error it was refused with, if it was.
async fn send(sm: &mut ServiceStateMachine, command: Value) -> (Value, Option<String>) {
    let command: Command = serde_json::from_value(command.clone())
        .unwrap_or_else(|e| panic!("the service does not know the command {command}: {e}"));
    let events = sm.handle_command(ServiceCommand::from(command)).await.unwrap();
    let refused = events.into_iter().find_map(|event| match event {
        Event::Error { code, text } => Some(format!("{code}: {text}")),
        _ => None,
    });
    (serde_json::to_value(sm.current_state()).unwrap(), refused)
}

/// Choose `tool`, which has to be one Forager knows, and agree to it.
async fn choose(sm: &mut ServiceStateMachine, tool: &str) {
    assert_eq!(send(sm, json!({"type": "SetTool", "tool": tool})).await.1, None);
    send(sm, json!({"type": "GiveConsent", "statement": forager_core::join::CONSENT_STATEMENT_NUMBER})).await;
}

fn set_key(tool: &str) -> Value {
    json!({"type": "SetToolKey", "tool": tool, "name": "ANTHROPIC_API_KEY", "key": KEY})
}

/// OpenRouter is Claude Code with another address and a key. Without the key a
/// start is refused before hivectl is asked.
#[tokio::test]
async fn openrouter_starts_with_its_key_and_address() {
    let dir = tempfile::tempdir().unwrap();
    let (hive, store) = <(Arc<FakeHiveClient>, Arc<FakeSecretStore>)>::default();
    let mut sm = service(&hive, &store, dir.path()).await;
    choose(&mut sm, "openrouter").await;
    let refused = send(&mut sm, json!({"type": "Start"})).await.1.unwrap_or_default();
    assert!(refused.starts_with("TOOL_KEY_NEEDED: "), "{refused}");
    assert!(refused.contains("API key") && refused.contains("Preferences"), "{refused}");
    assert_eq!(hive.relay_start_tools(), [""; 0]);

    let (state, refused) = send(&mut sm, set_key("openrouter")).await;
    assert_eq!(refused, None);
    assert_eq!(state["tool_keys"], json!({"openrouter": ["ANTHROPIC_API_KEY"]}));
    assert!(!state.to_string().contains(KEY));
    assert_eq!(send(&mut sm, json!({"type": "Start"})).await.1, None);
    assert_eq!(hive.relay_start_tools(), ["openrouter"]);
    assert_eq!(
        handed_on("openrouter", &store, dir.path()),
        format!("litellm https://openrouter.ai/api {KEY} off\n")
    );
}

/// A tool that needs a later hivectl than the others. An older one is not
/// asked to start it, and the reason says which one is needed.
#[tokio::test]
async fn a_tool_this_hivectl_is_too_old_for_says_which_one_it_needs() {
    let dir = tempfile::tempdir().unwrap();
    handed_on("codex", &Default::default(), dir.path());
    let program = dir.path().join("hivectl");
    let client = HivectlClient::lazy(Some(program.display().to_string()));
    let start = |tool: &str, version: &str| {
        let printed = json!({"schema": "hive.version/v1", "hivectl_version": version});
        std::fs::write(dir.path().join("hivectl.version"), printed.to_string()).unwrap();
        let _ = std::fs::remove_file(dir.path().join("hivectl.start"));
        let done = client.relay_start_with_tool("bees", 20, None, tool, None, Some(3));
        assert_eq!(done.is_ok(), dir.path().join("hivectl.start").exists());
        done.err().map(|error| error.to_string()).unwrap_or_default()
    };
    for (tool, older, first) in [
        // An older one can send the key to a server hive's own setup saved.
        ("openrouter", "6.438.1", "6.438.2"),
    ] {
        let refused = start(tool, older);
        assert!(refused.contains(&format!("needs hivectl {first} or newer")), "{tool}: {refused}");
        assert!(refused.contains(&format!("has {older}. Update hivectl")), "{tool}: {refused}");
        // A later release, and one built from source, which has no number.
        for version in [first, "99.0.0", "(devel)", "v0.0.0-20261221000000-abcdef123456"] {
            assert_eq!(start(tool, version), "", "{tool} with {version}");
        }
    }
    assert_eq!(start("codex", "6.400.0"), "");
}
