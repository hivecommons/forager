//! The default model and effort, and a hive's own. The tests talk to the
//! service the way the window does, in JSON.

use forager_core::hive::Hive;
use forager_core::hive::fake::FakeHiveClient;
use forager_core::join::CONSENT_STATEMENT_NUMBER;
use forager_core::protocol::{AuthToken, Command, Event};
use forager_core::service::ServiceCommand;
use forager_core::service::state_machine::ServiceStateMachine;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use tokio::sync::broadcast;

/// A service that starts over the settings in `dir`, with every setup check
/// passed.
async fn service(hive: &Arc<FakeHiveClient>, dir: &Path) -> ServiceStateMachine {
    let (tx, _rx) = broadcast::channel(16);
    let mut sm = ServiceStateMachine::new(AuthToken::new(), tx)
        .with_hive(hive.clone())
        .with_settings_file(dir.join("settings.json"));
    sm.finish_restore(hive.joined_hives()).await;
    let checks = json!({
        "container_runtime": "Ok", "hivectl": "Ok", "github_signin": "Ok", "claude_signin": "Ok",
    });
    send(&mut sm, json!({"type": "UpdateSetup", "checks": checks})).await;
    sm
}

/// Send `command`. The answer is the code of the error it was refused with, if
/// it was.
async fn send(sm: &mut ServiceStateMachine, command: Value) -> Option<String> {
    let command: Command = serde_json::from_value(command.clone())
        .unwrap_or_else(|e| panic!("the service does not know the command {command}: {e}"));
    let events = sm.handle_command(ServiceCommand::from(command)).await.unwrap();
    events.into_iter().find_map(|event| match event {
        Event::Error { code, .. } => Some(code),
        _ => None,
    })
}

async fn join(sm: &mut ServiceStateMachine, hive: &str) {
    let hub = "https://hub.example.com";
    send(sm, json!({"type": "JoinHive", "hub": hub, "hive": hive})).await;
}

fn default(model: &str, effort: &str) -> Value {
    json!({"type": "SetDefaultModel", "model": model, "effort": effort})
}

fn own(hive: &str, model: &str, effort: &str) -> Value {
    json!({"type": "SetModel", "hive": hive, "model": model, "effort": effort})
}

/// A model and effort in the state the window gets, as "model/effort": the
/// ones the next start uses, or those saved as the default or for the hive.
fn shown(sm: &ServiceStateMachine, field: &str) -> String {
    let state = serde_json::to_value(sm.current_state()).unwrap();
    match state.get(field) {
        Some(it) => format!("{}/{}", it["model"].as_str().unwrap(), it["effort"].as_str().unwrap()),
        None => "none".to_string(),
    }
}

/// What the last relay was started with.
fn started(hive: &FakeHiveClient) -> String {
    let last = hive.relay_start_models().pop().expect("no relay was started");
    last.map_or("none".to_string(), |(model, effort)| format!("{model}/{effort}"))
}

#[tokio::test]
async fn a_hive_follows_the_defaults_for_what_it_has_none_of() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    let mut sm = service(&hive, dir.path()).await;
    join(&mut sm, "bees").await;
    assert_eq!(shown(&sm, "relay_model"), "none");
    // An effort alone starts nothing. A model alone runs at effort high.
    send(&mut sm, default("", "low")).await;
    assert_eq!(shown(&sm, "relay_model"), "none");
    send(&mut sm, default("claude-opus-5-5", "")).await;
    assert_eq!(shown(&sm, "relay_model"), "claude-opus-5-5/high");

    send(&mut sm, default("claude-opus-5-5", "max")).await;
    send(&mut sm, own("bees", "claude-sonnet-5-5", "")).await;
    assert_eq!(shown(&sm, "relay_model"), "claude-sonnet-5-5/max");
    send(&mut sm, own("bees", "", "low")).await;
    assert_eq!(shown(&sm, "relay_model"), "claude-opus-5-5/low");
    assert_eq!(shown(&sm, "hive_model"), "/low");

    // Another hive has none, and the first one keeps its own over a restart.
    join(&mut sm, "wasps").await;
    assert_eq!(shown(&sm, "relay_model"), "claude-opus-5-5/max");
    join(&mut sm, "bees").await;
    let mut again = service(&hive, dir.path()).await;
    assert_eq!(shown(&again, "relay_model"), "claude-opus-5-5/low");
    // The default changes: only what the hive has none of follows it.
    send(&mut again, default("claude-fable-5-2", "medium")).await;
    assert_eq!(shown(&again, "relay_model"), "claude-fable-5-2/low");
    send(&mut again, own("bees", "", "")).await;
    assert_eq!(shown(&again, "relay_model"), "claude-fable-5-2/medium");
    assert_eq!(shown(&again, "hive_model"), "/");
}

#[tokio::test]
async fn a_start_uses_the_defaults_and_a_running_relay_keeps_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    let mut sm = service(&hive, dir.path()).await;
    join(&mut sm, "bees").await;
    send(&mut sm, json!({"type": "GiveConsent", "statement": CONSENT_STATEMENT_NUMBER})).await;
    send(&mut sm, default("claude-opus-5-5", "max")).await;
    assert_eq!(send(&mut sm, json!({"type": "Start"})).await, None);
    assert_eq!(started(&hive), "claude-opus-5-5/max");

    send(&mut sm, default("claude-sonnet-5-5", "low")).await;
    let state = serde_json::to_value(sm.current_state()).unwrap();
    assert_eq!(state["relay"]["model"], json!({"model": "claude-opus-5-5", "effort": "max"}));
    assert_eq!(shown(&sm, "relay_model"), "claude-sonnet-5-5/low");
    send(&mut sm, json!({"type": "Quit", "finish_first": false})).await;
    send(&mut sm, json!({"type": "Start"})).await;
    assert_eq!(started(&hive), "claude-sonnet-5-5/low");
}

/// A relay beside the hive's own is saved with the hive's model of that
/// moment, and does not follow a default that changes later.
#[tokio::test]
async fn a_named_relay_keeps_the_model_it_was_added_with() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    let mut sm = service(&hive, dir.path()).await;
    join(&mut sm, "bees").await;
    send(&mut sm, json!({"type": "GiveConsent", "statement": CONSENT_STATEMENT_NUMBER})).await;
    send(&mut sm, default("claude-opus-5-5", "max")).await;
    let add = json!({"type": "AddRelay", "name": "second", "model": "", "effort": ""});
    assert_eq!(send(&mut sm, add).await, None);
    send(&mut sm, default("claude-sonnet-5-5", "low")).await;
    assert_eq!(send(&mut sm, json!({"type": "Start", "relay": "second"})).await, None);
    // hivectl keeps it with the relay, so the start gives none.
    assert_eq!(hive.relay_add_models(), [("claude-opus-5-5".to_string(), "max".to_string())]);
    assert_eq!(started(&hive), "none");
}

/// What an earlier Forager saved is the hive's own, and is written back as it
/// was.
#[tokio::test]
async fn a_choice_saved_before_there_were_defaults_stays_the_hives_own() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("settings.json");
    let saved = json!({"bees": {"model": "claude-opus-5-5", "effort": "low"}});
    let settings = json!({"start_at_login": false, "quota_reserve_percent": 20, "relay_models": saved});
    std::fs::write(&file, settings.to_string()).unwrap();
    let mut sm = service(&Arc::new(FakeHiveClient::new()), dir.path()).await;
    join(&mut sm, "bees").await;
    let read = || serde_json::from_slice::<Value>(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(read()["relay_models"], saved);
    assert_eq!(read().get("default_models"), None);
    send(&mut sm, default("claude-sonnet-5-5", "max")).await;
    assert_eq!(shown(&sm, "relay_model"), "claude-opus-5-5/low");
    assert_eq!(shown(&sm, "hive_model"), "claude-opus-5-5/low");
    assert_eq!(read()["relay_models"], saved);
}

/// Each AI tool has its own default. An agy model that has its effort in its
/// name runs at that one, whatever effort is the default or the hive's.
#[tokio::test]
async fn each_tool_has_its_own_default() {
    let dir = tempfile::tempdir().unwrap();
    let mut sm = service(&Arc::new(FakeHiveClient::new()), dir.path()).await;
    join(&mut sm, "bees").await;
    send(&mut sm, default("claude-opus-5-5", "max")).await;
    send(&mut sm, json!({"type": "SetTool", "tool": "agy"})).await;
    assert_eq!((shown(&sm, "default_model"), shown(&sm, "relay_model")), ("/".into(), "none".into()));
    send(&mut sm, default("gemini-helium-high", "low")).await;
    assert_eq!(shown(&sm, "relay_model"), "gemini-helium-high/high");
    send(&mut sm, own("bees", "gemini-helium-medium", "")).await;
    assert_eq!(shown(&sm, "relay_model"), "gemini-helium-medium/medium");
    send(&mut sm, own("bees", "gemini-new", "")).await;
    assert_eq!(shown(&sm, "relay_model"), "gemini-new/low");
    send(&mut sm, json!({"type": "SetTool", "tool": "claude"})).await;
    assert_eq!(shown(&sm, "relay_model"), "claude-opus-5-5/max");
}

#[tokio::test]
async fn a_default_that_cannot_be_used_or_saved_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let mut sm = service(&Arc::new(FakeHiveClient::new()), dir.path()).await;
    send(&mut sm, default("claude-opus-5-5", "max")).await;
    for (model, effort) in [("claude opus", ""), ("claude-opus-5-5", "extreme"), ("", "extreme")] {
        let refused = send(&mut sm, default(model, effort)).await;
        assert_eq!(refused.as_deref(), Some("INVALID_MODEL"), "{model:?} {effort:?}");
        assert_eq!(shown(&sm, "default_model"), "claude-opus-5-5/max");
    }
    // A folder is where the settings file was: nothing can be saved there.
    let file = dir.path().join("settings.json");
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir(&file).unwrap();
    let command: Command = serde_json::from_value(default("claude-sonnet-5-5", "low")).unwrap();
    assert!(sm.handle_command(ServiceCommand::from(command)).await.is_err());
    assert_eq!(shown(&sm, "default_model"), "claude-opus-5-5/max");
}
