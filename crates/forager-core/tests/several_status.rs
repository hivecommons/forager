//! With several relays, the tray, the window title and the notifications speak
//! of all of them: one that needs something is named, wherever it runs.

use forager_core::hive::fake::FakeHiveClient;
use forager_core::hive::{Hive, RelayModel};
use forager_core::join::CONSENT_STATEMENT_NUMBER;
use forager_core::protocol::{AuthToken, Command, Event};
use forager_core::reason::Reason;
use forager_core::service::ServiceCommand;
use forager_core::service::state_machine::ServiceStateMachine;
use forager_core::state::{ForagerState, Mode};
use forager_core::status::{StatusKind, fallback_notice, surface};
use serde_json::{Value, json};
use std::sync::Arc;
use tokio::sync::broadcast;

fn row(name: &str, mode: &str, task: bool, reason: Option<Reason>) -> Value {
    let task = task.then(|| {
        json!({"repository": "example/repo", "issue_or_pr": "#1", "elapsed_seconds": 60})
    });
    json!({"name": name, "mode": mode, "relay": null, "task": task, "reason": reason, "quota": null})
}

/// The state with the hive's own relay `bees` idle, and `named` beside it.
fn state(named: &[Value]) -> ForagerState {
    let mut state = ServiceStateMachine::initial_state();
    state.mode = Mode::Idle;
    state.reason = Some(Reason::no_work());
    let hive = json!({
        "hub_url": "https://hub.example.com", "hive_name": "bees",
        "description": null, "open_work_count": 1,
    });
    state.hive = Some(serde_json::from_value(hive).unwrap());
    let own = row("bees", "Idle", false, state.reason.clone());
    let rows: Vec<Value> = std::iter::once(own).chain(named.iter().cloned()).collect();
    state.relays = serde_json::from_value(json!(rows)).unwrap();
    state
}

fn signed_out() -> Value {
    row("docs-scan", "NeedsAttention", false, Some(Reason::agy_sign_in_needed()))
}

#[test]
fn the_tray_counts_the_relays_that_work() {
    let two = [row("docs", "Working", true, None), row("scan", "Draining", true, None)];
    let shown = surface(&state(&two));
    assert_eq!(shown.kind, StatusKind::Working);
    assert_eq!(shown.title, "Forager — 2 of 3 relays working");
    assert_eq!(shown.summary, "Forager: 2 of 3 relays working");
    let paused = surface(&state(&[row("docs", "Paused", false, Some(Reason::paused()))]));
    assert_eq!((paused.kind, paused.summary.as_str()), (StatusKind::Paused, "Forager: 0 of 2 relays working"));
}

#[test]
fn the_tray_names_the_relay_that_needs_attention() {
    let shown = surface(&state(&[row("docs", "Working", true, None), signed_out()]));
    assert_eq!(shown.kind, StatusKind::NeedsAttention);
    assert_eq!(shown.title, "Forager — docs-scan needs attention");
    let why = Reason::agy_sign_in_needed().text().to_string();
    assert_eq!(shown.summary, format!("Forager: docs-scan needs attention: {why}"));
}

#[test]
fn without_a_tray_a_notification_names_it_once() {
    let (before, after) = (state(&[row("docs-scan", "Idle", false, None)]), state(&[signed_out()]));
    let notice = fallback_notice(Some(surface(&before).kind), &after).expect("a notification");
    assert_eq!(notice.title, "docs-scan needs attention");
    assert!(notice.body.contains("Follow the steps on the Status page"), "{}", notice.body);
    assert_eq!(fallback_notice(Some(surface(&after).kind), &after), None);
}

#[test]
fn a_relay_that_finishes_its_last_task_is_not_said_to_have_no_work() {
    let shown = surface(&state(&[row("docs", "Draining", false, Some(Reason::no_work()))]));
    assert_eq!(shown.relays, ["docs: Finishing the current task"]);
}

/// The relay `docs` runs beside the hive's own, or without it, and its GitHub
/// sign-in ends.
#[tokio::test]
async fn an_expired_sign_in_of_a_named_relay_is_notified_once() {
    let hive = Arc::new(FakeHiveClient::new());
    hive.add_joined_externally("bees", "https://hub.example.com");
    hive.set_active_profile("bees");
    let model = RelayModel { model: "claude-opus-5-5", effort: "high" };
    hive.hive_add_relay("bees", "docs", "claude", model).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut sm = ServiceStateMachine::new(AuthToken::new(), broadcast::channel(16).0)
        .with_hive(hive.clone())
        .with_settings_file(dir.path().join("settings.json"));
    let checks = json!({
        "container_runtime": "Ok", "hivectl": "Ok", "github_signin": "Ok", "claude_signin": "Ok",
    });
    for command in [
        json!({"type": "UpdateSetup", "checks": checks}),
        json!({"type": "JoinHive", "hub": "https://hub.example.com", "hive": "bees"}),
        json!({"type": "GiveConsent", "statement": CONSENT_STATEMENT_NUMBER}),
        json!({"type": "Start", "relay": "docs"}),
    ] {
        let command: Command = serde_json::from_value(command).unwrap();
        sm.handle_command(ServiceCommand::from(command)).await.unwrap();
    }
    assert_eq!(sm.current_state().relays.len(), 1, "docs does not run");

    let mut status = serde_json::to_value(hive.get_relay_status()).unwrap();
    status["status"] = json!("held");
    status["idle_reason"] = json!("login_expired");
    status["login"] = json!("github");
    hive.set_named_relay_status("docs", serde_json::from_value(status).unwrap());
    let mut notices = Vec::new();
    for _ in 0..3 {
        notices.extend(sm.poll_relay().await.into_iter().filter_map(|event| match event {
            Event::Notice { reason } => Some(reason),
            _ => None,
        }));
    }
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(notices[0].contains("your GitHub login has expired"), "{notices:?}");
}

/// hivectl names the second copy of `docs` `docs.2`; the pages show "docs 2".
#[test]
fn a_copy_of_a_relay_has_the_name_the_pages_show() {
    let needs = row("docs.2", "NeedsAttention", false, Some(Reason::agy_sign_in_needed()));
    let (before, after) =
        (state(&[row("docs.2", "Working", true, None)]), state(std::slice::from_ref(&needs)));
    assert_eq!(surface(&before).relays, ["docs 2: Working — example/repo #1"]);
    assert_eq!(surface(&after).title, "Forager — docs 2 needs attention");
    let notice = fallback_notice(Some(surface(&before).kind), &after).expect("a notification");
    assert_eq!(notice.title, "docs 2 needs attention");
}
