//! A service that starts again goes back to the hive the contributor chose
//! last, whichever one hivectl has as its active profile.

use forager_core::hive::fake::FakeHiveClient;
use forager_core::hive::Hive;
use forager_core::protocol::{AuthToken, Command};
use forager_core::service::state_machine::ServiceStateMachine;
use forager_core::service::ServiceCommand;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;
use tokio::sync::broadcast;

/// Send `command` as the window writes it.
async fn send(sm: &mut ServiceStateMachine, command: Value) {
    let command: Command = serde_json::from_value(command).unwrap();
    sm.handle_command(ServiceCommand::from(command)).await.unwrap();
}

/// A service that starts over the settings in `dir` and reads hivectl's hives.
async fn service(hive: &Arc<FakeHiveClient>, dir: &Path) -> ServiceStateMachine {
    let (tx, _rx) = broadcast::channel(16);
    let mut sm = ServiceStateMachine::new(AuthToken::new(), tx)
        .with_hive(hive.clone())
        .with_settings_file(dir.join("settings.json"));
    sm.finish_restore(hive.joined_hives()).await;
    sm
}

fn chosen(sm: &ServiceStateMachine) -> Option<&str> {
    sm.current_state().hive.as_ref().map(|hive| hive.hive_name.as_str())
}

/// Two hives: `bees`, joined first and so hivectl's active one, and `wasps`,
/// which the contributor chose after it.
async fn wasps_chosen_after_bees(dir: &Path) -> Arc<FakeHiveClient> {
    let hive = Arc::new(FakeHiveClient::new());
    let mut sm = service(&hive, dir).await;
    for name in ["bees", "wasps"] {
        send(&mut sm, json!({"type": "JoinHive", "hub": "https://hub.example.com", "hive": name})).await;
    }
    assert_eq!(chosen(&sm), Some("wasps"));
    hive.set_active_profile("bees");
    hive
}

#[tokio::test]
async fn a_restart_goes_back_to_the_hive_chosen_last() {
    let dir = tempfile::tempdir().unwrap();
    let hive = wasps_chosen_after_bees(dir.path()).await;
    let mut sm = service(&hive, dir.path()).await;
    assert_eq!(chosen(&sm), Some("wasps"));

    // Choosing the hive that was joined before counts as well.
    send(&mut sm, json!({"type": "JoinHive", "hub": "https://hub.example.com", "hive": "bees"})).await;
    hive.set_active_profile("wasps");
    assert_eq!(chosen(&service(&hive, dir.path()).await), Some("bees"));
}

#[tokio::test]
async fn a_chosen_hive_that_hivectl_no_longer_has_gives_way_to_the_active_one() {
    let dir = tempfile::tempdir().unwrap();
    wasps_chosen_after_bees(dir.path()).await;

    let hive = Arc::new(FakeHiveClient::new());
    hive.add_joined_externally("ants", "https://hub.example.com");
    hive.add_joined_externally("bees", "https://hub.example.com");
    hive.set_active_profile("bees");
    assert_eq!(chosen(&service(&hive, dir.path()).await), Some("bees"));
}
