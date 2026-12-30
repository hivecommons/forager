//! The skin chosen in Preferences is saved, and only a known one is.

use forager_core::protocol::{AuthToken, Command, Event};
use forager_core::service::ServiceCommand;
use forager_core::service::state_machine::ServiceStateMachine;
use serde_json::{Value, json};
use std::path::Path;
use tokio::sync::broadcast;

fn machine(file: &Path) -> ServiceStateMachine {
    let (tx, _rx) = broadcast::channel(16);
    ServiceStateMachine::new(AuthToken::new(), tx).with_settings_file(file.to_path_buf())
}

async fn choose(sm: &mut ServiceStateMachine, skin: &str) -> Vec<Event> {
    let command = json!({"type": "UpdateSettings", "skin": skin});
    let command: Command = serde_json::from_value(command).unwrap();
    sm.handle_command(ServiceCommand::from(command)).await.unwrap()
}

fn saved(file: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap()
}

#[tokio::test]
async fn a_skin_is_kept_until_the_hives_is_chosen_again() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("settings.json");
    std::fs::write(&file, r#"{"start_at_login": true, "quota_reserve_percent": 35}"#).unwrap();
    let mut sm = machine(&file);
    assert_eq!(sm.current_state().skin, None);

    choose(&mut sm, "nord").await;
    assert_eq!(sm.current_state().skin.as_deref(), Some("nord"));
    assert_eq!(saved(&file)["skin"], json!("nord"));
    assert_eq!(saved(&file)["quota_reserve_percent"], json!(35));
    assert_eq!(machine(&file).current_state().skin.as_deref(), Some("nord"), "after a restart");

    choose(&mut sm, "of-the-hive").await;
    assert_eq!(sm.current_state().skin, None);
    assert_eq!(saved(&file).get("skin"), None);
}

/// "Hive" is the name of a built-in skin, not the choice that follows the
/// hive, so choosing it is kept (#888).
#[tokio::test]
async fn the_hive_skin_is_kept_as_a_choice_of_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("settings.json");
    let mut sm = machine(&file);
    choose(&mut sm, "hive").await;
    assert_eq!(sm.current_state().skin.as_deref(), Some("hive"));
    assert_eq!(saved(&file)["skin"], json!("hive"));
    assert_eq!(machine(&file).current_state().skin.as_deref(), Some("hive"), "after a restart");
}

#[tokio::test]
async fn an_unknown_skin_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("settings.json");
    let mut sm = machine(&file);
    choose(&mut sm, "terminal").await;
    let events = choose(&mut sm, "../../etc").await;
    let refused = |event: &Event| matches!(event, Event::Error { code, .. } if code == "UNKNOWN_SKIN");
    assert!(events.iter().any(refused), "{events:?}");
    assert_eq!(saved(&file)["skin"], json!("terminal"));
}
