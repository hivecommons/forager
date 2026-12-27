//! The settings of one relay: its role, model, effort and limits, saved at once
//! and used from its next start. The tests talk to the service the way the
//! window does, in JSON.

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

/// A service with its settings in `dir` and every setup check passed.
async fn service(hive: &Arc<FakeHiveClient>, dir: &Path) -> ServiceStateMachine {
    let (tx, _rx) = broadcast::channel(16);
    let mut sm = ServiceStateMachine::new(AuthToken::new(), tx)
        .with_hive(hive.clone())
        .with_settings_file(dir.join("settings.json"));
    let checks = json!({
        "container_runtime": "Ok", "hivectl": "Ok", "github_signin": "Ok", "claude_signin": "Ok",
    });
    send(&mut sm, json!({"type": "UpdateSetup", "checks": checks})).await;
    sm.finish_restore(hive.joined_hives()).await;
    sm
}

/// Send `command`. The answer is the code of the error it was refused with.
async fn send(sm: &mut ServiceStateMachine, command: Value) -> Option<String> {
    let command: Command = serde_json::from_value(command.clone())
        .unwrap_or_else(|e| panic!("the service does not know the command {command}: {e}"));
    let events = sm.handle_command(ServiceCommand::from(command)).await.unwrap();
    events.into_iter().find_map(|event| match event {
        Event::Error { code, .. } => Some(code),
        _ => None,
    })
}

fn state(sm: &ServiceStateMachine) -> Value {
    serde_json::to_value(sm.current_state()).unwrap()
}

/// A service for the hive "bees", with a relay added as "docs".
async fn with_docs(hive: &Arc<FakeHiveClient>, dir: &Path) -> ServiceStateMachine {
    let mut sm = service(hive, dir).await;
    let join = json!({"type": "JoinHive", "hub": "https://hub.example.com", "hive": "bees"});
    assert_eq!(send(&mut sm, join).await, None);
    send(&mut sm, json!({"type": "GiveConsent", "statement": CONSENT_STATEMENT_NUMBER})).await;
    let add = json!({"type": "AddRelay", "name": "docs", "model": "claude-opus-5-5", "effort": "high"});
    assert_eq!(send(&mut sm, add).await, None);
    sm
}

fn edit(name: &str, more: Value) -> Value {
    let mut command = json!({"type": "EditRelay", "name": name});
    command.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    command
}

#[tokio::test]
async fn a_named_relay_is_changed_without_adding_it_again() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    let mut sm = with_docs(&hive, dir.path()).await;
    let change = json!({"role": "reviewer", "model": "claude-sonnet-5-5", "effort": "medium",
        "limits": {"memory_gb": 7}});
    assert_eq!(send(&mut sm, edit("docs", change)).await, None);

    let saved = &hive.joined_hives().unwrap()[0].relay_models["docs"];
    assert_eq!((saved.model.as_str(), saved.effort.as_str()), ("claude-sonnet-5-5", "medium"));
    let now = state(&sm);
    assert_eq!(now["relay_roles"], json!({"docs": "reviewer"}));
    assert_eq!(now["relay_limits"], json!({"docs": {"memory_gb": 7}}));
    // The hive's own relay keeps what it has.
    assert_eq!(now["hive_limits"], json!({}));

    // It is kept over a restart of the service, and goes with the relay.
    let mut sm = service(&hive, dir.path()).await;
    assert_eq!(state(&sm)["relay_limits"], json!({"docs": {"memory_gb": 7}}));
    assert_eq!(send(&mut sm, json!({"type": "RemoveRelay", "name": "docs"})).await, None);
    assert_eq!(state(&sm)["relay_limits"], Value::Null);
}

#[tokio::test]
async fn a_start_has_the_limits_of_its_relay_and_else_of_the_hive() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    let mut sm = with_docs(&hive, dir.path()).await;
    let limits = json!({"memory_gb": 6, "cpus": 3});
    send(&mut sm, json!({"type": "SetLimits", "hive": "bees", "limits": limits})).await;
    send(&mut sm, edit("docs", json!({"limits": {"memory_gb": 8}}))).await;
    assert_eq!(send(&mut sm, json!({"type": "Start"})).await, None);
    assert_eq!(send(&mut sm, json!({"type": "Start", "relay": "docs"})).await, None);
    let given = serde_json::to_value(hive.relay_start_limits()).unwrap();
    let docs = json!({"memory_gb": 8, "cpus": 3});
    assert_eq!(given, json!([limits, docs]));

    // A change while they run is for the next start: the window shows both.
    send(&mut sm, edit("docs", json!({"limits": {"memory_gb": 12}}))).await;
    let now = state(&sm);
    assert_eq!(now["started_limits"], json!({"bees": limits, "docs": docs}));
    assert_eq!(now["relay_limits"], json!({"docs": {"memory_gb": 12}}));
}

#[tokio::test]
async fn the_hives_own_relay_is_changed_with_one_command_too() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    let mut sm = with_docs(&hive, dir.path()).await;
    let change = json!({"role": "scanner", "model": "claude-opus-5-5", "effort": "max",
        "limits": {"cpus": 4}});
    assert_eq!(send(&mut sm, edit("bees", change)).await, None);
    let now = state(&sm);
    assert_eq!(now["relay_role"], "scanner");
    assert_eq!(now["hive_model"], json!({"model": "claude-opus-5-5", "effort": "max"}));
    assert_eq!(now["relay_model"], now["hive_model"]);
    assert_eq!(now["hive_limits"], json!({"cpus": 4}));

    // Without a model and limits it follows the defaults again.
    assert_eq!(send(&mut sm, edit("bees", json!({}))).await, None);
    let now = state(&sm);
    assert_eq!(now["hive_model"], json!({"model": "", "effort": ""}));
    assert_eq!((&now["relay_role"], &now["hive_limits"]), (&Value::Null, &json!({})));
}

#[tokio::test]
async fn a_refused_change_leaves_everything_as_it_was() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    let mut sm = with_docs(&hive, dir.path()).await;
    let before = state(&sm);
    let good = json!({"role": "reviewer", "model": "m", "effort": "high", "limits": {"cpus": 1}});
    let with = |key: &str, value: Value| {
        let mut change = good.clone();
        change[key] = value;
        change
    };
    for (name, change, code) in [
        ("docs", with("role", json!("no spaces here")), "INVALID_ROLE"),
        ("docs", with("effort", json!("a lot")), "INVALID_MODEL"),
        ("docs", with("limits", json!({"cpus": 0})), "INVALID_LIMITS"),
        ("other", good.clone(), "NO_RELAY"),
    ] {
        assert_eq!(send(&mut sm, edit(name, change)).await.as_deref(), Some(code));
        assert_eq!(state(&sm), before, "{code}");
    }
    let error = forager_core::hive::HiveError::Other("hivectl said no".to_string());
    hive.set_fail("hive_edit_relay", error);
    assert_eq!(send(&mut sm, edit("docs", good)).await.as_deref(), Some("EDIT_RELAY_FAILED"));
    assert_eq!(state(&sm), before);
}

#[tokio::test]
async fn a_change_that_cannot_be_saved_is_not_used() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    let mut sm = with_docs(&hive, dir.path()).await;
    let change = |role: &str| json!({"role": role, "model": "m", "effort": "low", "limits": {"cpus": 1}});
    assert_eq!(send(&mut sm, edit("docs", json!({"role": "reviewer"}))).await, None);
    let before = (state(&sm), hive.joined_hives().unwrap()[0].relay_models.clone());

    // A folder where the new file is written first: nothing can be saved.
    let in_the_way = dir.path().join("settings.json.tmp");
    std::fs::create_dir(&in_the_way).unwrap();
    for relay in ["docs", "bees"] {
        let command: Command = serde_json::from_value(edit(relay, change("fixer"))).unwrap();
        assert!(sm.handle_command(ServiceCommand::from(command)).await.is_err(), "{relay}");
    }
    std::fs::remove_dir(&in_the_way).unwrap();
    let now = (state(&sm), hive.joined_hives().unwrap()[0].relay_models.clone());
    assert_eq!(now, before);

    // Nor does it come back with the next change that is saved, or after one
    // that hivectl refused.
    let error = forager_core::hive::HiveError::Other("hivectl said no".to_string());
    hive.set_fail("hive_edit_relay", error);
    assert!(send(&mut sm, edit("docs", change("fixer"))).await.is_some());
    assert_eq!(send(&mut sm, json!({"type": "SetReserve", "percent": 30})).await, None);
    let file = std::fs::read_to_string(dir.path().join("settings.json")).unwrap();
    assert!(!file.contains("fixer") && file.contains("reviewer"), "{file}");
}

/// hivectl looks for a hive with the name before a relay with it, so the change
/// could reach that hive instead. Such a relay can only be saved in a shell.
#[tokio::test]
async fn a_relay_named_like_a_joined_hive_is_not_changed() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    let mut sm = with_docs(&hive, dir.path()).await;
    let docs = hive.joined_hives().unwrap()[0].relay_models["docs"].clone();
    let own = forager_core::hive::RelayModel { model: &docs.model, effort: &docs.effort };
    hive.hive_add_relay("bees", "wasps", "claude", own).unwrap();
    hive.add_joined_externally("wasps", "https://other.example.com");
    let before = (state(&sm), hive.joined_hives().unwrap()[0].relay_models.clone());

    let with_model = json!({"role": "reviewer", "model": "m", "effort": "low", "limits": {"cpus": 1}});
    let without_model = json!({"role": "reviewer", "limits": {"cpus": 1}});
    for change in [with_model, without_model] {
        for name in ["wasps", "Wasps"] {
            let refused = send(&mut sm, edit(name, change.clone())).await;
            assert_eq!(refused.as_deref(), Some("NO_RELAY"), "{name}: {change}");
        }
    }
    let now = (state(&sm), hive.joined_hives().unwrap()[0].relay_models.clone());
    assert_eq!(now, before);
}
