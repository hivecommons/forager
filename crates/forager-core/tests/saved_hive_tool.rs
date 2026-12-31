//! The AI tool saved on a hive's own profile in hivectl can be changed or
//! cleared from Forager (#889). The tests talk to the service the way the
//! window does, in the protocol's JSON.

use forager_core::hive::fake::FakeHiveClient;
use forager_core::hive::{Hive, HiveError};
use forager_core::protocol::{AuthToken, Command, Event};
use forager_core::service::state_machine::ServiceStateMachine;
use forager_core::service::ServiceCommand;
use pretty_assertions::assert_eq;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;
use tokio::sync::broadcast;

/// A hivectl that can save an AI tool on a hive's profile.
fn fake() -> Arc<FakeHiveClient> {
    let fake = Arc::new(FakeHiveClient::new());
    let mut caps = fake.capabilities().unwrap();
    caps.hivectl_set_ai_tool = true;
    fake.set_capabilities(caps);
    fake
}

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

fn saved_tool(hive: &str, tool: Option<&str>) -> Value {
    json!({"type": "SetSavedHiveTool", "hive": hive, "tool": tool})
}

fn own_model(hive: &str, model: &str, effort: &str) -> Value {
    json!({"type": "SetModel", "hive": hive, "model": model, "effort": effort})
}

/// The tools hivectl has saved on the profile of `hive`.
fn profile_tools(fake: &FakeHiveClient, hive: &str) -> Vec<String> {
    let joined = fake.joined_hives().unwrap();
    joined.into_iter().find(|j| j.name == hive).unwrap().own_tools
}

fn settings_file(dir: &Path) -> String {
    std::fs::read_to_string(dir.join("settings.json")).unwrap()
}

#[tokio::test]
async fn a_change_saves_the_tool_in_hivectl_and_forager_and_clears_the_old_model() {
    let dir = tempfile::tempdir().unwrap();
    let fake = fake();
    let mut sm = service(&fake, dir.path()).await;
    send(&mut sm, join("bees")).await;
    let (state, _) = send(&mut sm, own_model("bees", "claude-opus-5-5", "high")).await;
    assert_eq!(state["relay_model"]["model"], "claude-opus-5-5");

    let (state, refused) = send(&mut sm, saved_tool("bees", Some("codex"))).await;
    assert_eq!((refused, &state["tool"]), (None, &json!("codex")));
    assert_eq!(profile_tools(&fake, "bees"), ["codex"]);
    // The model saved with Claude Code is not one for Codex, and does not come
    // back with Claude Code either.
    assert!(!settings_file(dir.path()).contains("claude-opus-5-5"), "{}", settings_file(dir.path()));

    let (state, refused) = send(&mut sm, saved_tool("bees", None)).await;
    assert_eq!((refused, &state["tool"]), (None, &json!("claude")));
    assert_eq!(state["relay_model"], json!(null));
    assert_eq!(profile_tools(&fake, "bees"), Vec::<String>::new());
    // The hive follows the default again, also after a restart.
    let sm = service(&fake, dir.path()).await;
    let state = serde_json::to_value(sm.current_state()).unwrap();
    assert_eq!((&state["tool"], &state["hive_tool"]), (&json!("claude"), &json!(null)));
}

#[tokio::test]
async fn a_change_hivectl_refuses_leaves_forager_as_it_was() {
    let dir = tempfile::tempdir().unwrap();
    let fake = fake();
    let mut sm = service(&fake, dir.path()).await;
    send(&mut sm, join("bees")).await;
    send(&mut sm, own_model("bees", "claude-opus-5-5", "high")).await;
    let before: Value = serde_json::from_str(&settings_file(dir.path())).unwrap();
    fake.set_fail("hive_set_ai_tool", HiveError::Other("refused".into()));

    let (state, refused) = send(&mut sm, saved_tool("bees", Some("codex"))).await;
    assert_eq!(refused.as_deref(), Some("SAVED_TOOL_FAILED"));
    assert_eq!((&state["tool"], &state["relay_model"]["model"]), (&json!("claude"), &json!("claude-opus-5-5")));
    let after: Value = serde_json::from_str(&settings_file(dir.path())).unwrap();
    assert_eq!(after, before);
    assert_eq!(profile_tools(&fake, "bees"), Vec::<String>::new());
}

#[tokio::test]
async fn an_older_hivectl_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(FakeHiveClient::new());
    let mut sm = service(&fake, dir.path()).await;
    send(&mut sm, join("bees")).await;

    let (state, refused) = send(&mut sm, saved_tool("bees", Some("codex"))).await;
    assert_eq!((refused.as_deref(), &state["tool"]), (Some("SAVED_TOOL_FAILED"), &json!("claude")));
    assert!(!settings_file(dir.path()).contains("codex"));
}

#[tokio::test]
async fn only_the_chosen_hive_and_a_known_tool_are_changed() {
    let dir = tempfile::tempdir().unwrap();
    let fake = fake();
    let mut sm = service(&fake, dir.path()).await;
    send(&mut sm, join("bees")).await;
    send(&mut sm, join("wasps")).await;

    let (_, refused) = send(&mut sm, saved_tool("bees", Some("codex"))).await;
    assert_eq!(refused.as_deref(), Some("SAVED_TOOL_REFUSED"));
    let (_, refused) = send(&mut sm, saved_tool("wasps", Some("no-such-tool"))).await;
    assert_eq!(refused.as_deref(), Some("UNKNOWN_TOOL"));
    assert_eq!(profile_tools(&fake, "bees"), Vec::<String>::new());
    assert_eq!(profile_tools(&fake, "wasps"), Vec::<String>::new());
}
