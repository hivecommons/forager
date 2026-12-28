//! A relay added beside the hive's own can have a monthly spending cap in
//! hivectl. A start by Forager does not switch the cap off, and a relay that
//! reached it says so.
#![cfg(unix)]

use forager_core::hive::Hive;
use forager_core::hive::fake::FakeHiveClient;
use forager_core::hive::hivectl::HivectlClient;
use forager_core::service::relay::status_reason;
use std::os::unix::fs::PermissionsExt;
use std::sync::Mutex;

/// One start at a time: a script that is still being written cannot be run, and
/// a process started meanwhile by another test holds it open.
static ONE: Mutex<()> = Mutex::new(());

/// Start `relay` of an AI tool without a usage reading with hivectl `version`.
/// Gives what the relay is told: the usage check, and the number of tasks.
/// hivectl has `docs` with a cap, `open` with a budget without one, and `scan`.
fn start(relay: &str, version: &str) -> Result<String, String> {
    let _one = ONE.lock().unwrap_or_else(|failed| failed.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hivectl");
    let given = dir.path().join("given");
    let script = format!(
        r#"#!/bin/sh
case "$1 $2" in
"hives list") echo '{{"hives":[{{"name":"bees","hub":"wss://bees.example/contribute","relays":[
    {{"name":"docs","backend":"omp","budget":{{"kind":"pay_per_use","monthly_cap_usd":40}}}},
    {{"name":"open","backend":"omp","budget":{{"kind":"pay_per_use"}}}},"scan"]}}]}}' ;;
"version -o") echo '{{"hivectl_version":"{version}"}}' ;;
"relay start") echo "${{HIVE_CONTRIBUTOR_QUOTA_GUARD-none}} ${{HIVE_MAX_NEW_TASKS-none}}" > '{}' ;;
*) exit 1 ;;
esac"#,
        given.display()
    );
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    let client = HivectlClient::lazy(Some(path.to_string_lossy().into_owned()));
    client.relay_start_with_tool(relay, 20, None, "omp", None, Some(3)).map_err(|e| e.to_string())?;
    Ok(std::fs::read_to_string(given).unwrap().trim().to_string())
}

/// `off` switches the cap off together with the usage check, so a relay with a
/// cap is not given it. Its copies have the same cap. The number of tasks stays.
#[test]
fn a_start_does_not_switch_the_cap_off() {
    let capped = ["docs", "Docs", "docs.2"];
    let given = capped.map(|relay| start(relay, "v6.446.0").unwrap());
    assert_eq!(given, ["none 3", "none 3", "none 3"], "{capped:?}");
    let others = ["bees", "scan", "scan.2", "open"];
    let given = others.map(|relay| start(relay, "v6.446.0").unwrap());
    assert_eq!(given, ["off 3", "off 3", "off 3", "off 3"], "{others:?}");
}

/// Before v6.432.0 hivectl does not tell the relay of its cap: it would spend
/// with no end, or be held for ever.
#[test]
fn an_older_hivectl_does_not_start_a_relay_with_a_cap() {
    let refused = start("docs", "v6.431.1").unwrap_err();
    assert!(refused.contains("spending cap") && refused.contains("6.432.0"), "{refused}");
    assert_eq!(start("scan", "v6.431.1").unwrap(), "off 3");
}

/// The usage of the AI tool has nothing to do with it, and no reset ends it.
#[test]
fn a_cap_that_was_reached_is_not_called_the_quota_reserve() {
    let mut status = FakeHiveClient::new().get_relay_status();
    status.idle_reason = Some("budget_hold".into());
    assert_eq!(status_reason(&status).unwrap().code(), "SPENDING_CAP_REACHED");
}
