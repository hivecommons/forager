//! Whether Forager starts at login is saved by the service alone: the
//! window asks over the socket, because the service caches the settings
//! file at its start and writes the whole of it back on every change, so a
//! file the window wrote itself would be reverted by the next change made
//! from that cache.

use forager_core::protocol::{AuthToken, Command};
use forager_core::service::ServiceCommand;
use forager_core::service::state_machine::ServiceStateMachine;
use serde_json::{Value, json};
use std::path::Path;
use tokio::sync::broadcast;

/// A state machine with the settings at `file`, as a service started on
/// them has.
async fn machine(file: &Path) -> ServiceStateMachine {
    let (tx, _rx) = broadcast::channel(16);
    ServiceStateMachine::new(AuthToken::new(), tx).with_settings_file(file.to_path_buf())
}

/// The command a window sends, as the line the socket carries it.
async fn send(sm: &mut ServiceStateMachine, command: Value) {
    let command: Command = serde_json::from_value(command).unwrap();
    sm.handle_command(ServiceCommand::from(command)).await.unwrap();
}

/// What the settings file at `file` says now.
fn saved(file: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap()
}

/// The window turns "start at login" on, and a later change the service
/// owns keeps the choice instead of writing the copy cached at the
/// service's start, which still says the choice was off, over it.
#[tokio::test]
async fn a_start_at_login_choice_survives_a_later_settings_change() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("settings.json");
    std::fs::write(&file, r#"{"start_at_login": false, "quota_reserve_percent": 20}"#).unwrap();
    let mut sm = machine(&file).await;

    send(&mut sm, json!({"type": "UpdateSettings", "start_at_login": true})).await;
    assert_eq!(saved(&file)["start_at_login"], json!(true));

    send(&mut sm, json!({"type": "UpdateSettings", "quota_reserve_percent": 50})).await;
    assert_eq!(saved(&file)["start_at_login"], json!(true));
    assert_eq!(saved(&file)["quota_reserve_percent"], json!(50));
}

/// The older window's way of setting the reserve, which carries no choice
/// of starting at login, leaves the choice as it is.
#[tokio::test]
async fn a_reserve_change_alone_leaves_the_start_at_login_choice_alone() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("settings.json");
    std::fs::write(&file, r#"{"start_at_login": true, "quota_reserve_percent": 20}"#).unwrap();
    let mut sm = machine(&file).await;

    send(&mut sm, json!({"type": "SetReserve", "percent": 35})).await;
    assert_eq!(saved(&file)["start_at_login"], json!(true));
    assert_eq!(saved(&file)["quota_reserve_percent"], json!(35));
}
