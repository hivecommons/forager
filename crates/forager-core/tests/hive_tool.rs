//! A hive can have an AI tool of its own; the others have the default. The tests
//! talk to the service the way the window does, in the protocol's JSON.

use forager_core::hive::fake::FakeHiveClient;
use forager_core::hive::Hive;
use forager_core::join::CONSENT_STATEMENT_NUMBER;
use forager_core::protocol::{AuthToken, Command, Event};
use forager_core::service::state_machine::ServiceStateMachine;
use forager_core::service::ServiceCommand;
use pretty_assertions::assert_eq;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;
use tokio::sync::broadcast;

/// A service over the settings in `dir`, with every setup check passed, that
/// has read hivectl's hives.
async fn service(fake: &Arc<FakeHiveClient>, dir: &Path) -> ServiceStateMachine {
    let (tx, _rx) = broadcast::channel(16);
    let mut sm = ServiceStateMachine::new(AuthToken::new(), tx)
        .with_hive(fake.clone())
        .with_settings_file(dir.join("settings.json"));
    let checks = json!({
        "container_runtime": "Ok", "hivectl": "Ok", "github_signin": "Ok", "claude_signin": "Ok",
    });
    send(&mut sm, json!({"type": "UpdateSetup", "checks": checks})).await;
    sm.finish_restore(fake.joined_hives()).await;
    sm
}

/// Send `command` as the window writes it. The answer is the state after it,
/// and the code of the error it was refused with, if it was.
async fn send(sm: &mut ServiceStateMachine, command: Value) -> (Value, Option<String>) {
    let command: Command = serde_json::from_value(command).unwrap();
    let events = sm.handle_command(ServiceCommand::from(command)).await.unwrap();
    let refused = events.into_iter().find_map(|event| match event {
        Event::Error { code, .. } => Some(code),
        _ => None,
    });
    (serde_json::to_value(sm.current_state()).unwrap(), refused)
}

fn join(hive: &str) -> Value {
    json!({"type": "JoinHive", "hub": "https://hub.example.com", "hive": hive})
}

/// The command for the AI tool of `hive`, or for the default.
fn set_tool(hive: Option<&str>, tool: &str) -> Value {
    json!({"type": "SetTool", "hive": hive, "tool": tool})
}

/// The tool of the joined hive, the one it has of its own, and the default.
fn tools(state: &Value) -> [Option<&str>; 3] {
    [&state["tool"], &state["hive_tool"], &state["defaults"]["tool"]].map(Value::as_str)
}

#[tokio::test]
async fn a_hive_follows_the_default_until_it_has_a_tool_of_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(FakeHiveClient::new());
    let mut sm = service(&fake, dir.path()).await;
    send(&mut sm, join("bees")).await;
    let (state, _) = send(&mut sm, set_tool(None, "agy")).await;
    assert_eq!(tools(&state), [Some("agy"), None, Some("agy")]);

    let (state, refused) = send(&mut sm, set_tool(Some("bees"), "codex")).await;
    assert_eq!((tools(&state), refused), ([Some("codex"), Some("codex"), Some("agy")], None));
    // Another hive has the default, also one that is changed later.
    let (state, _) = send(&mut sm, join("wasps")).await;
    assert_eq!(tools(&state), [Some("agy"), None, Some("agy")]);
    let (state, _) = send(&mut sm, set_tool(None, "claude")).await;
    assert_eq!(tools(&state), [Some("claude"), None, Some("claude")]);

    // It comes back with the hive, also after a restart.
    send(&mut sm, join("bees")).await;
    let mut sm = service(&fake, dir.path()).await;
    let state = serde_json::to_value(sm.current_state()).unwrap();
    assert_eq!(tools(&state), [Some("codex"), Some("codex"), Some("claude")]);
    // And goes with an empty one.
    let (state, refused) = send(&mut sm, set_tool(Some("bees"), "")).await;
    assert_eq!((tools(&state), refused), ([Some("claude"), None, Some("claude")], None));
    let written = std::fs::read_to_string(dir.path().join("settings.json")).unwrap();
    assert!(!written.contains("hive_tools"), "{written}");
}

/// Preferences says which hive a saved key is for, also while another one is
/// chosen.
#[tokio::test]
async fn the_state_has_the_own_tool_of_every_hive() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(FakeHiveClient::new());
    let mut sm = service(&fake, dir.path()).await;
    send(&mut sm, join("bees")).await;
    let (state, _) = send(&mut sm, set_tool(Some("bees"), "vllm")).await;
    assert_eq!(state["hive_tools"], json!({"bees": "vllm"}));
    let (state, _) = send(&mut sm, join("wasps")).await;
    assert_eq!((&state["hive_tool"], &state["hive_tools"]), (&json!(null), &json!({"bees": "vllm"})));
    send(&mut sm, join("bees")).await;
    let (state, _) = send(&mut sm, set_tool(Some("bees"), "")).await;
    assert_eq!(state.get("hive_tools"), None);
}

#[tokio::test]
async fn the_relay_starts_with_the_hives_own_tool_and_its_model() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(FakeHiveClient::new());
    let mut sm = service(&fake, dir.path()).await;
    send(&mut sm, join("bees")).await;
    send(&mut sm, json!({"type": "GiveConsent", "statement": CONSENT_STATEMENT_NUMBER})).await;
    let default = |model: &str| json!({"type": "SetDefaultModel", "model": model, "effort": "high"});
    send(&mut sm, default("claude-opus-5-5")).await;

    // The defaults beside it are of the hive's tool; those of the default tool
    // are apart, for Preferences.
    let (state, _) = send(&mut sm, set_tool(Some("bees"), "codex")).await;
    assert_eq!(state["default_model"]["model"], "");
    assert_eq!(state["defaults"]["model"]["model"], "claude-opus-5-5");
    // A default model is still one for the default tool.
    let (state, _) = send(&mut sm, default("claude-sonnet-5-5")).await;
    assert_eq!(state["default_model"]["model"], "");
    assert_eq!(state["defaults"]["model"]["model"], "claude-sonnet-5-5");
    assert_eq!(state.get("relay_model"), None);

    let own = json!({"type": "SetModel", "hive": "bees", "model": "gpt-6.2-sol", "effort": ""});
    let (state, _) = send(&mut sm, own).await;
    assert_eq!(state["relay_model"], json!({"model": "gpt-6.2-sol", "effort": "high"}));
    assert_eq!(send(&mut sm, json!({"type": "Start"})).await.1, None);
    assert_eq!(fake.relay_start_tools(), ["codex"]);

    // Following the default again, the hive has the default model too.
    send(&mut sm, json!({"type": "Quit", "finish_first": false})).await;
    let (state, _) = send(&mut sm, set_tool(Some("bees"), "")).await;
    assert_eq!(state["relay_model"]["model"], "claude-sonnet-5-5");
}

#[tokio::test]
async fn a_tool_is_refused_only_when_a_running_relay_would_go_on_with_another() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(FakeHiveClient::new());
    let mut sm = service(&fake, dir.path()).await;
    send(&mut sm, join("bees")).await;
    send(&mut sm, json!({"type": "GiveConsent", "statement": CONSENT_STATEMENT_NUMBER})).await;
    send(&mut sm, set_tool(Some("bees"), "codex")).await;
    send(&mut sm, json!({"type": "Start"})).await;

    // The hive's own tool stays, so the default can change.
    let (state, refused) = send(&mut sm, set_tool(None, "agy")).await;
    assert_eq!((tools(&state), refused), ([Some("codex"), Some("codex"), Some("agy")], None));
    for tool in ["claude", ""] {
        let (state, refused) = send(&mut sm, set_tool(Some("bees"), tool)).await;
        assert_eq!(refused.as_deref(), Some("TOOL_WHILE_RUNNING"), "{tool:?}");
        assert_eq!(tools(&state), [Some("codex"), Some("codex"), Some("agy")]);
    }

    let (_, refused) = send(&mut sm, set_tool(Some("wasps"), "agy")).await;
    assert_eq!(refused.as_deref(), Some("TOOL_NOT_JOINED"));
    let (_, refused) = send(&mut sm, set_tool(Some("bees"), "no-such-tool")).await;
    assert_eq!(refused.as_deref(), Some("UNKNOWN_TOOL"));
    let (state, refused) = send(&mut sm, set_tool(None, "")).await;
    assert_eq!(refused.as_deref(), Some("UNKNOWN_TOOL"));
    assert_eq!(tools(&state), [Some("codex"), Some("codex"), Some("agy")]);
}

#[tokio::test]
async fn a_tool_without_a_usage_reading_has_its_task_limit_where_it_is_used() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(FakeHiveClient::new());
    let mut sm = service(&fake, dir.path()).await;
    send(&mut sm, join("bees")).await;
    let limits = |state: &Value| (state["task_limit"].as_u64(), state["defaults"]["task_limit"].as_u64());
    let (state, _) = send(&mut sm, set_tool(None, "pi")).await;
    assert_eq!(limits(&state), (Some(3), Some(3)));
    let (state, _) = send(&mut sm, set_tool(Some("bees"), "claude")).await;
    assert_eq!(limits(&state), (None, Some(3)));
}
