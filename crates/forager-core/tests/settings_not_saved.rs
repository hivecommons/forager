//! A role or a model that cannot be saved is not used, as a share of the quota
//! or an AI tool that cannot be saved is not.

use forager_core::hive::fake::FakeHiveClient;
use forager_core::hive::{Hive, RelayModel};
use forager_core::join::CONSENT_STATEMENT_NUMBER;
use forager_core::protocol::{AuthToken, Command};
use forager_core::service::ServiceCommand;
use forager_core::service::state_machine::ServiceStateMachine;
use serde_json::{Value, json};
use std::sync::Arc;
use tokio::sync::broadcast;

async fn send(sm: &mut ServiceStateMachine, command: &Value) -> bool {
    let command: Command = serde_json::from_value(command.clone()).unwrap();
    sm.handle_command(ServiceCommand::from(command)).await.is_ok()
}

#[tokio::test]
async fn a_role_or_a_model_that_cannot_be_saved_is_not_used() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("settings.json");
    let hive = Arc::new(FakeHiveClient::new());
    let (tx, _rx) = broadcast::channel(16);
    let mut sm = ServiceStateMachine::new(AuthToken::new(), tx)
        .with_hive(hive.clone())
        .with_settings_file(file.clone());
    let model = |model: &str| json!({"type": "SetModel", "hive": "bees", "model": model, "effort": "high"});
    for command in [
        json!({"type": "UpdateSetup", "checks": {
            "container_runtime": "Ok", "hivectl": "Ok", "github_signin": "Ok", "claude_signin": "Ok",
        }}),
        json!({"type": "JoinHive", "hub": "https://hub.example.com", "hive": "bees"}),
        json!({"type": "GiveConsent", "statement": CONSENT_STATEMENT_NUMBER}),
        json!({"type": "SetRole", "role": "reviewer"}),
        model("claude-opus-5-5"),
    ] {
        assert!(send(&mut sm, &command).await, "{command}");
    }
    let docs = RelayModel { model: "claude-opus-5-5", effort: "high" };
    hive.hive_add_relay("bees", "docs", "claude", docs).unwrap();
    assert!(send(&mut sm, &json!({"type": "SetRole", "relay": "docs", "role": "reviewer"})).await);
    let saved = std::fs::read_to_string(&file).unwrap();

    // A folder where the new file is written first: nothing can be saved.
    let in_the_way = dir.path().join("settings.json.tmp");
    std::fs::create_dir(&in_the_way).unwrap();
    for command in [
        json!({"type": "SetRole", "role": "fixer"}),
        json!({"type": "SetRole", "relay": "docs", "role": "fixer"}),
        model("claude-haiku-5-5"),
    ] {
        assert!(!send(&mut sm, &command).await, "{command} is answered with an error");
    }
    std::fs::remove_dir(&in_the_way).unwrap();

    // The next start does not use them, and the next save does not write them.
    assert!(send(&mut sm, &json!({"type": "Start"})).await);
    assert!(send(&mut sm, &json!({"type": "Start", "relay": "docs"})).await);
    let used = format!("{:?} {:?}", hive.relay_starts(), hive.relay_start_models());
    assert!(!used.contains("fixer") && !used.contains("haiku"), "the relays started with {used}");
    assert!(send(&mut sm, &json!({"type": "Quit", "finish_first": false})).await);
    let now = std::fs::read_to_string(&file).unwrap();
    assert!(!now.contains("fixer") && !now.contains("haiku"), "before {saved}\nnow {now}");
}
