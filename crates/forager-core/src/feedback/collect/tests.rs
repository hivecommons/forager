use super::*;
use serde_json::json;

/// What the background service says, with `more` in it.
fn state(more: serde_json::Value) -> ForagerState {
    let first = crate::service::state_machine::ServiceStateMachine::initial_state();
    let mut state = json!(first);
    state["reason"] = json!({ "NoWork": { "action": "" } });
    state["hive"] = json!({
        "hub_url": "https://hub.sunflower.example/x", "hive_name": "sunflower",
        "description": null, "open_work_count": 0,
    });
    state["mode"] = json!("Idle");
    state
        .as_object_mut()
        .unwrap()
        .extend(more.as_object().unwrap().clone());
    serde_json::from_value(state).unwrap()
}

#[test]
fn the_facts_are_read_from_what_the_programs_print() {
    let hivectl = |printed| hivectl_version(printed);
    assert_eq!(hivectl(Some(r#"{"hivectl_version":"6.415.8"}"#)), "6.415.8");
    assert_eq!(hivectl(Some("hivectl 5")), "of an unknown version");
    assert_eq!(hivectl(None), "not found");
    assert_eq!(
        containers(Some("28.1"), Some("podman version 5.7.0")),
        "Docker 28.1, Podman 5.7.0"
    );
    assert_eq!(containers(None, None), "No container program answers");
    assert_eq!(
        distribution("ID=x\nPRETTY_NAME=\"Aurora 45\"\n"),
        "Aurora 45"
    );
    assert_eq!(distribution(""), "An unknown Linux");
}

#[test]
fn every_name_the_service_knows_is_to_be_hidden() {
    let task = json!({ "repository": "acme/rocket", "issue_or_pr": "#7", "elapsed_seconds": 1, "progress": null });
    let relay = json!({ "name": "night-shift", "mode": "Working", "relay": null, "task": task, "reason": null, "quota": null });
    let private = from_state(Some(&state(json!({
        "relays": [relay],
        "relay_roles": { "weekend": "reviewer" },
        "starting": { "relay": "morning", "downloading": false, "since": 1 },
        "tool_addresses": { "litellm": "https://litellm.acme.example:4000/x" },
    }))));
    assert_eq!(private.hives, ["sunflower"]);
    assert_eq!(private.addresses, ["hub.sunflower.example", "litellm.acme.example:4000"]);
    assert_eq!(private.relays, ["night-shift", "morning", "weekend"]);
    assert_eq!(private.repositories, ["acme/rocket"]);
}

#[test]
fn each_relay_is_told_with_its_reason() {
    let told = |more| {
        let relays = relays(&state(more)).into_iter();
        relays
            .map(|relay| (relay.name, relay.doing))
            .collect::<Vec<_>>()
    };
    let relay = json!({ "name": "night-shift", "mode": "Working", "relay": null, "task": null, "reason": null, "quota": null });
    assert_eq!(
        told(json!({ "relays": [relay] })),
        [("night-shift".into(), "Working".into())]
    );
    let alone = told(json!({}));
    assert_eq!(alone, [("sunflower".into(), "Idle (NO_WORK)".into())]);
    assert_eq!(told(json!({ "hive": null })), [] as [(String, String); 0]);
}

/// It is a likely reason for the report. It has no relay any more, so the list
/// of those that run does not have it.
#[test]
fn a_relay_that_ended_by_itself_is_told_too() {
    let relay = |name, mode, reason| json!({ "name": name, "mode": mode, "relay": null, "task": null, "reason": reason, "quota": null });
    let stopped = json!({ "RelayStopped": { "action": "" } });
    let with = |running: &[serde_json::Value]| {
        let ended = relay("night-shift", "NeedsAttention", stopped.clone());
        state(json!({ "relays": running, "ended": [ended] }))
    };
    let told = |state: &ForagerState| {
        let relays = relays(state).into_iter();
        relays
            .map(|relay| format!("{}: {}", relay.name, relay.doing))
            .collect::<Vec<_>>()
    };
    let ended = "night-shift: NeedsAttention (RELAY_STOPPED)";
    let docs = relay("docs", "Working", json!(null));
    assert_eq!(told(&with(&[docs])), ["docs: Working", ended]);
    // Why the chosen hive has no relay stays in the report.
    assert_eq!(told(&with(&[])), ["sunflower: Idle (NO_WORK)", ended]);
    assert_eq!(from_state(Some(&with(&[]))).relays, ["night-shift"]);
}

#[test]
fn the_report_names_the_commit_of_the_running_build() {
    let version = env!("CARGO_PKG_VERSION");
    let build = |modified| BuildCommit {
        commit: "e193e9d9".into(),
        modified,
        committed_at: Some(1_798_282_120),
    };
    assert_eq!(forager("browser", None), format!("Forager {version} (browser)"));
    assert_eq!(
        forager("browser", Some(build(false))),
        format!("Forager {version} (browser), commit e193e9d9")
    );
    assert_eq!(
        forager("browser", Some(build(true))),
        format!("Forager {version} (browser), commit e193e9d9 with local changes")
    );
}
