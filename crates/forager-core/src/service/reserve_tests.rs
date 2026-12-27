//! A share kept for the contributor that is changed while a relay starts, or
//! while a relay that already runs is looked for, applies to that relay too.
//! hivectl does its part outside the state lock, so the change comes between
//! the two halves of it here.

use super::ServiceCommand;
use super::relay;
use super::state_machine::{ServiceStateMachine, StartPlan, start_relay_watched};
use crate::hive::fake::FakeHiveClient;
use crate::protocol::{AuthToken, Command};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use tokio::sync::broadcast;

async fn send(sm: &mut ServiceStateMachine, command: Value) {
    let command: Command = serde_json::from_value(command).unwrap();
    sm.handle_command(ServiceCommand::from(command)).await.unwrap();
}

/// A service that may start the relays `bees`, the hive's own, and `docs`.
/// The settings say that `docs` ran when an earlier service was lost.
async fn service(hive: &Arc<FakeHiveClient>, dir: &Path) -> ServiceStateMachine {
    let settings = dir.join("settings.json");
    let saved = json!({
        "start_at_login": false, "quota_reserve_percent": 20,
        "consent": {"statement": crate::join::CONSENT_STATEMENT_NUMBER, "given_at": 1_798_000_000},
        "named_running": {"docs": "claude"},
    });
    std::fs::write(&settings, saved.to_string()).unwrap();
    hive.add_joined_externally("bees", "https://hub.example.com");
    let (tx, _rx) = broadcast::channel(16);
    let mut sm = ServiceStateMachine::new(AuthToken::new(), tx)
        .with_hive(hive.clone())
        .with_settings_file(settings);
    sm.finish_restore(crate::hive::Hive::joined_hives(hive.as_ref())).await;
    let checks = json!({
        "container_runtime": "Ok", "hivectl": "Ok", "github_signin": "Ok", "claude_signin": "Ok",
    });
    send(&mut sm, json!({"type": "UpdateSetup", "checks": checks})).await;
    sm
}

/// The contributor keeps 90% for themselves; the stand-in's relays have 80%
/// left.
async fn keep_more(sm: &mut ServiceStateMachine) {
    send(sm, json!({"type": "SetReserve", "percent": 90})).await;
}

/// The reason shown for `docs` and for the hive's own relay after a check.
async fn reasons(sm: &mut ServiceStateMachine) -> [Value; 2] {
    sm.poll_relay().await;
    let state = serde_json::to_value(sm.current_state()).unwrap();
    [state["relays"][0]["reason"].clone(), state["reason"].clone()]
}

fn is_held(reason: &Value) -> bool {
    reason.get("QuotaReserveReached").is_some()
}

#[tokio::test]
async fn a_reserve_raised_while_a_named_relay_starts_holds_it() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    let mut sm = service(&hive, dir.path()).await;
    let StartPlan::Relay { client, profile, reserve, role, tool, model, max_new_tasks } =
        sm.begin_start_named("docs").await
    else {
        panic!("docs is not started");
    };
    let started =
        start_relay_watched(client, profile, reserve, role, tool, model, max_new_tasks, None).await;
    keep_more(&mut sm).await;
    sm.finish_start(started).await;

    let [docs, _] = reasons(&mut sm).await;
    assert!(is_held(&docs), "docs takes tasks below the 90% kept: {docs}");
}

#[tokio::test]
async fn a_reserve_raised_while_named_relays_are_looked_for_holds_them() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    hive.start_relay_externally("docs");
    let mut sm = service(&hive, dir.path()).await;
    let (client, reserve, relays) = sm.begin_adopt_named().unwrap();
    let found = relay::adopt_named(client.as_ref(), reserve, relays);
    keep_more(&mut sm).await;
    sm.finish_adopt_named(found).await;

    let [docs, _] = reasons(&mut sm).await;
    assert!(is_held(&docs), "docs takes tasks below the 90% kept: {docs}");
}

#[tokio::test]
async fn a_reserve_raised_while_the_hives_own_relay_is_looked_for_holds_it() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    hive.start_relay_externally("bees");
    let mut sm = service(&hive, dir.path()).await;
    let (client, reserve, tool) = sm.begin_adopt().unwrap();
    let found = relay::adopt_running(client.as_ref(), reserve, Some("bees"), &tool);
    keep_more(&mut sm).await;
    sm.finish_adopt(Ok(found)).await;

    let [_, own] = reasons(&mut sm).await;
    assert!(is_held(&own), "bees takes tasks below the 90% kept: {own}");
}
