//! What a relay does beside its hive's task, or when it has none: it repairs
//! the contributor's own pull requests, and looks at them for comments. The
//! service is given a hivectl that prints what the test wrote for each relay
//! and writes down what it was asked.
#![cfg(unix)]

use forager_core::hive::Hive;
use forager_core::hive::hivectl::HivectlClient;
use forager_core::join::CONSENT_STATEMENT_NUMBER;
use forager_core::protocol::{AuthToken, Command, Event};
use forager_core::service::ServiceCommand;
use forager_core::service::relay::adopt_running;
use forager_core::service::state_machine::ServiceStateMachine;
use forager_core::status::{StatusKind, surface};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tempfile::TempDir;
use tokio::sync::broadcast;

/// A hive that says its version to everyone who asks. Its address.
fn hive() -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for mut client in listener.incoming().flatten() {
            let _ = client.read(&mut [0; 4096]);
            let body = r#"{"api_version":"6.0.0"}"#;
            let _ = write!(
                client,
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    address
}

/// hivectl, with the relays bees and docs of the hive bees. `asked` has what it
/// was asked. The file `intake` has the relays that take no repairs, one a
/// line, the relay named in `refuses` does not take any again, and that in
/// `stays_drained` cannot take new tasks again.
fn hivectl(dir: &Path, features: &[&str]) -> PathBuf {
    let path = dir.join("hivectl");
    let script = r#"#!/bin/sh
cd 'DIR' || exit 1
case "$1 $2" in
"version "*) echo '{"hivectl_version":"6.443.0"}' ;;
"capabilities "*) echo '{"features":FEATURES}' ;;
"hives list") sed "s|HUB|$(cat hub)|" hives.json ;;
"relay status")
    [ -e "$3.json" ] || { echo '{"state":"stopped"}'; exit 0; }
    if grep -qsx "$3" intake; then all=true; else all=false; fi
    sed "s/INTAKE/$all/" "$3.json" ;;
"relay start") echo "start $3" >> asked ;;
"relay resume") if grep -qsx "$3" stays_drained; then echo 'Error: no answer' >&2; exit 1; fi ;;
"relay stop") echo "stop $3" >> asked; rm -f "$3.json" ;;
"relay intake")
    echo "intake $3 $4" >> asked
    if [ "$4" = --stop ]; then echo "$3" >> intake
    elif grep -qsx "$3" refuses; then echo 'Error: the relay has not applied the request' >&2; exit 1
    else grep -vx "$3" intake > left; mv left intake; fi ;;
esac
"#
    .replace("DIR", &dir.display().to_string())
    .replace("FEATURES", &json!(features).to_string());
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    // A forking test thread can make exec fail briefly with "text file busy".
    // Without arguments the script does nothing.
    for _ in 0..500 {
        if std::process::Command::new(&path).status().is_ok() {
            return path;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("{} cannot run", path.display());
}

const FEATURES: [&str; 6] = [
    "relay.start",
    "relay.pause",
    "relay.status_tasks",
    "relay.intake",
    "github.sign_in_stdin",
    "profiles.preserve_unknown",
];

struct Setup {
    dir: TempDir,
    client: Arc<HivectlClient>,
}

impl Setup {
    fn new(features: &[&str]) -> Setup {
        let dir = tempfile::tempdir().unwrap();
        let path = hivectl(dir.path(), features);
        let client = Arc::new(HivectlClient::lazy(Some(path.display().to_string())));
        let setup = Setup { dir, client };
        let relays = json!([{"name": "docs", "backend": "claude"}]);
        let hives = json!([{"name": "bees", "hub": "HUB", "active": true, "relays": relays}]);
        setup.write("hives.json", &hives.to_string());
        // Forager joins no address without encryption. The version is asked of
        // the address hivectl has, which is the test's own from the start on.
        setup.write("hub", "https://hub.example");
        setup
    }

    /// `relay` says from now on that it is in `state` for `reason`, and has
    /// `tasks`: the running ones by role, as hivectl lists them.
    fn says(&self, relay: &str, state: &str, reason: Value, tasks: &[Value]) {
        let task = tasks.iter().find(|task| task["role"] == "primary");
        let status = json!({
            "schema": "hive.relay.status/v1", "name": relay, "hive": "bees",
            "state": state, "reason": reason, "task": task, "tasks": tasks,
            "isolation": {"runtime": "podman"}, "intake": {"all": "INTAKE"},
            "quota": {"source": "automatic", "state": "available",
                      "left_percent": 80, "reserve_percent": 20},
        });
        // `true` or `false` is put there, not a text.
        let text = status.to_string().replace("\"INTAKE\"", "INTAKE");
        std::fs::write(self.dir.path().join(format!("{relay}.json")), text).unwrap();
    }

    fn write(&self, file: &str, text: &str) {
        std::fs::write(self.dir.path().join(file), text).unwrap();
    }

    /// What hivectl was asked since the last call: `intake` and `stop`.
    fn asked(&self) -> Vec<String> {
        let path = self.dir.path().join("asked");
        let asked = std::fs::read_to_string(&path).unwrap_or_default();
        let _ = std::fs::remove_file(path);
        asked.lines().filter(|line| !line.starts_with("start")).map(str::to_string).collect()
    }

    /// The service, with both relays running. Each says what `says` gave it.
    async fn service(&self) -> ServiceStateMachine {
        let mut sm = ServiceStateMachine::new(AuthToken::new(), broadcast::channel(16).0)
            .with_hive(self.client.clone())
            .with_settings_file(self.dir.path().join("settings.json"));
        let checks = json!({
            "container_runtime": "Ok", "hivectl": "Ok", "github_signin": "Ok", "claude_signin": "Ok",
        });
        send(&mut sm, json!({"type": "UpdateSetup", "checks": checks})).await;
        let join = json!({"type": "JoinHive", "hub": "https://hub.example", "hive": "bees"});
        assert_eq!(send(&mut sm, join).await, None);
        self.write("hub", &hive());
        send(&mut sm, json!({"type": "GiveConsent", "statement": CONSENT_STATEMENT_NUMBER})).await;
        for start in [json!({"type": "Start"}), json!({"type": "Start", "relay": "docs"})] {
            assert_eq!(send(&mut sm, start).await, None);
        }
        self.asked();
        sm
    }

    /// The service, with both relays on a task.
    async fn with_two_tasks(&self) -> ServiceStateMachine {
        for relay in ["bees", "docs"] {
            self.says(relay, "working", Value::Null, &[row("primary", 12)]);
        }
        self.service().await
    }
}

/// A row of hivectl's `tasks`, running for an hour.
fn row(role: &str, number: u32) -> Value {
    json!({
        "id": format!("{role}-{number}"), "role": role, "hive": "bees", "repo": "example/repo",
        "number": number, "started_at": "2026-12-26T10:00:00Z", "state": "running",
    })
}

/// The look at all open pull requests names none.
fn look() -> Value {
    json!({"id": "review", "role": "review_round", "started_at": "2026-12-26T10:00:00Z", "state": "running"})
}

/// Send `command` as the window writes it. The answer is the code of the error
/// it was refused with, if it was.
async fn send(sm: &mut ServiceStateMachine, command: Value) -> Option<String> {
    let command: Command = serde_json::from_value(command).unwrap();
    let events = sm.handle_command(ServiceCommand::from(command)).await.unwrap();
    events.into_iter().find_map(|event| match event {
        Event::Error { code, .. } => Some(code),
        _ => None,
    })
}

fn shown(sm: &ServiceStateMachine) -> Value {
    serde_json::to_value(sm.current_state()).unwrap()
}

/// What `relay` does beside its task, without the times.
fn beside(relay: &Value) -> Vec<(String, String)> {
    let rows = relay["beside"].as_array().cloned().unwrap_or_default();
    let text = |row: &Value, key: &str| row[key].as_str().unwrap().to_string();
    rows.iter()
        .map(|row| {
            assert!(row["elapsed_seconds"].as_u64().unwrap() > 0);
            let name = format!("{}{}", text(row, "repository"), text(row, "issue_or_pr"));
            (text(row, "kind"), name)
        })
        .collect()
}

fn repair(number: u32) -> (String, String) {
    ("Repair".into(), format!("example/repo#{number}"))
}

#[tokio::test]
async fn the_state_says_what_a_relay_does_beside_its_task() {
    let hive = Setup::new(&FEATURES);
    let mut sm = hive.with_two_tasks().await;
    assert_eq!(beside(&shown(&sm)["relay"]), []);

    // One that waits is not shown: the relay does nothing for it.
    let mut waits = row("parallel_fix", 15);
    waits["state"] = json!("paused");
    let rows = [row("primary", 12), row("parallel_fix", 14), waits];
    hive.says("bees", "working", Value::Null, &rows);
    hive.says("docs", "idle", json!("no_work"), &[look()]);
    sm.poll_relay().await;
    let state = shown(&sm);
    assert_eq!(beside(&state["relay"]), [repair(14)]);
    assert_eq!(state["task"]["issue_or_pr"], "#12");
    let docs = &state["relays"][1];
    assert_eq!(beside(&docs["relay"]), [("Review".to_string(), String::new())]);
    assert_eq!((&docs["mode"], &docs["reason"]), (&json!("Working"), &Value::Null));
}

/// It works, although its hive has no task for it.
#[tokio::test]
async fn a_relay_that_only_repairs_is_at_work() {
    let hive = Setup::new(&FEATURES);
    let mut sm = hive.with_two_tasks().await;
    hive.says("docs", "idle", json!("no_work"), &[]);
    hive.says("bees", "idle", json!("no_work"), &[row("parallel_fix", 14)]);
    sm.poll_relay().await;
    let state = shown(&sm);
    let doing = (&state["mode"], &state["task"], &state["reason"]);
    assert_eq!(doing, (&json!("Working"), &Value::Null, &Value::Null));
    assert_eq!(surface(sm.current_state()).summary, "Forager: 1 of 2 relays working");

    // No new tasks: it still repairs, and the tray says so.
    send(&mut sm, json!({"type": "NoNewTasks"})).await;
    hive.says("bees", "idle", json!("drained"), &[row("parallel_fix", 14)]);
    sm.poll_relay().await;
    assert_eq!(shown(&sm)["mode"], "Draining");
    assert_eq!(surface(sm.current_state()).kind, StatusKind::Working);
    // For a sign-in that ended the contributor has to do something.
    send(&mut sm, json!({"type": "AllowNewTasks"})).await;
    hive.says("bees", "held", json!("login_expired"), &[row("parallel_fix", 14)]);
    sm.poll_relay().await;
    assert_eq!(shown(&sm)["mode"], "NeedsAttention");

    // Nothing is left of it once the relay is stopped.
    send(&mut sm, json!({"type": "Quit", "finish_first": false})).await;
    assert_eq!(beside(&shown(&sm)["relay"]), []);
}

/// The hive's own relay and the one beside it, with the command that stops it
/// after its task.
const STOPS: [(&str, &str); 3] = [
    ("bees", r#"{"type": "Quit", "relay": "bees", "finish_first": true}"#),
    ("docs", r#"{"type": "Quit", "relay": "docs", "finish_first": true}"#),
    ("bees", r#"{"type": "Exit", "finish_first": true}"#),
];

#[tokio::test]
async fn a_stop_after_the_task_waits_for_a_repair() {
    for (relay, stop) in STOPS {
        let hive = Setup::new(&FEATURES);
        let mut sm = hive.with_two_tasks().await;
        hive.says(relay, "idle", json!("no_work"), &[row("parallel_fix", 14)]);
        sm.poll_relay().await;
        send(&mut sm, serde_json::from_str(stop).unwrap()).await;
        hive.says(relay, "idle", json!("drained"), &[row("parallel_fix", 14)]);
        sm.poll_relay().await;
        let ended = format!("stop {relay}");
        assert!(!hive.asked().contains(&ended), "{stop} ended the repair");
        hive.says(relay, "idle", json!("drained"), &[]);
        sm.poll_relay().await;
        assert!(hive.asked().contains(&ended), "{stop} left the relay running");
    }
}

/// A repair that begins while Forager waits would put the stop off again.
#[tokio::test]
async fn a_stop_after_the_task_takes_no_new_repairs() {
    for (relay, stop) in STOPS {
        let hive = Setup::new(&FEATURES);
        let mut sm = hive.with_two_tasks().await;
        send(&mut sm, serde_json::from_str(stop).unwrap()).await;
        let asked = hive.asked();
        assert!(asked.contains(&format!("intake {relay} --stop")), "{stop}: {asked:?}");
        sm.poll_relay().await;
        assert_eq!(hive.asked(), [""; 0], "asked again");

        assert_eq!(send(&mut sm, json!({"type": "KeepContributing"})).await, None);
        let again: Vec<_> = asked.iter().map(|line| line.replace("--stop", "--resume")).collect();
        assert_eq!(hive.asked(), again, "{stop}");
        assert_eq!(shown(&sm).get("after_task"), None);
    }
}

/// These two keep the relay, which may repair its pull requests meanwhile.
#[tokio::test]
async fn no_new_tasks_and_a_pause_leave_the_repairs_alone() {
    let hive = Setup::new(&FEATURES);
    let mut sm = hive.with_two_tasks().await;
    for command in ["NoNewTasks", "AllowNewTasks", "Pause", "Resume"] {
        for relay in [Value::Null, json!("docs")] {
            send(&mut sm, json!({"type": command, "relay": relay})).await;
        }
        assert_eq!(hive.asked(), [""; 0], "{command}");
    }
}

/// An older hivectl cannot do it. The stop then works as it did.
#[tokio::test]
async fn a_hivectl_without_the_command_is_not_asked() {
    let features = FEATURES.map(|name| if name == "relay.intake" { "relay.permit" } else { name });
    let hive = Setup::new(&features);
    let mut sm = hive.with_two_tasks().await;
    send(&mut sm, json!({"type": "Quit", "finish_first": true})).await;
    assert_eq!(shown(&sm)["after_task"], "Stop");
    send(&mut sm, json!({"type": "KeepContributing"})).await;
    assert_eq!(hive.asked(), [""; 0]);
}

/// The relay must not be shown at work while it still refuses repairs.
#[tokio::test]
async fn keep_contributing_says_when_the_relay_does_not_take_repairs_again() {
    let hive = Setup::new(&FEATURES);
    let mut sm = hive.with_two_tasks().await;
    send(&mut sm, json!({"type": "Quit", "relay": "docs", "finish_first": true})).await;
    hive.write("refuses", "docs\n");
    let refused = send(&mut sm, json!({"type": "KeepContributing"})).await;
    assert_eq!(refused.as_deref(), Some("RELAY_RESUME_FAILED"));
    assert_eq!(shown(&sm)["relays"][1]["after_task"], "Stop");
    hive.write("refuses", "");
    assert_eq!(send(&mut sm, json!({"type": "KeepContributing"})).await, None);
    let retried = ["intake docs --stop", "intake docs --resume", "intake docs --resume"];
    assert_eq!(hive.asked(), retried);
}

/// A service that is lost while a stop waits leaves a relay that takes nothing.
/// The next one keeps "No new tasks", and lets it repair again.
#[tokio::test]
async fn a_relay_found_after_such_a_stop_takes_repairs_again() {
    let hive = Setup::new(&FEATURES);
    hive.write("intake", "bees\n");
    hive.write("hub", &self::hive());
    let found = || {
        let client = hive.client.clone();
        let found = tokio::task::spawn_blocking(move || {
            adopt_running(client.as_ref(), 20, None, "claude").unwrap().unwrap()
        });
        async { found.await.unwrap() }
    };
    // Made in a terminal, for a relay that takes tasks: not Forager's.
    hive.says("bees", "working", Value::Null, &[row("primary", 12)]);
    found().await;
    assert_eq!(hive.asked(), [""; 0]);

    hive.says("bees", "draining", json!("drain_requested"), &[row("primary", 12)]);
    let relay = found().await.relay;
    assert!(relay.contributor_held());
    assert_eq!(hive.asked(), ["intake bees --resume"]);
}

/// Another hive has to wait for a repair, as for a task.
#[tokio::test]
async fn no_other_hive_is_chosen_during_a_repair() {
    let hive = Setup::new(&FEATURES);
    let mut sm = hive.with_two_tasks().await;
    hive.says("bees", "idle", json!("no_work"), &[]);
    hive.says("docs", "idle", json!("drained"), &[row("parallel_fix", 14)]);
    send(&mut sm, json!({"type": "NoNewTasks", "relay": "docs"})).await;
    sm.poll_relay().await;
    let join = json!({"type": "JoinHive", "hub": "https://other.example", "hive": "wasps"});
    assert_eq!(send(&mut sm, join).await.as_deref(), Some("SWITCH_WHILE_WORKING"));
}

/// A relay found after a crash refuses repairs, and could not be told at
/// once to take them again. The contributor chooses "Finish the current task,
/// then stop" once more.
#[tokio::test]
async fn a_second_stop_after_a_crash_takes_no_new_repairs_either() {
    let hive = Setup::new(&FEATURES);
    hive.write("intake", "bees\n");
    hive.write("hub", &self::hive());
    hive.write("refuses", "bees\n");
    hive.says("bees", "draining", json!("drain_requested"), &[row("primary", 12)]);
    let mut sm = ServiceStateMachine::new(AuthToken::new(), broadcast::channel(16).0)
        .with_hive(hive.client.clone())
        .with_settings_file(hive.dir.path().join("settings.json"));
    sm.finish_restore(hive.client.joined_hives()).await;
    let (client, reserve, tool) = sm.begin_adopt().unwrap();
    let found = tokio::task::spawn_blocking(move || {
        adopt_running(client.as_ref(), reserve, Some("bees"), &tool)
    });
    sm.finish_adopt(found.await).await;
    assert_eq!(hive.asked(), ["intake bees --resume"], "the first try, which fails");

    hive.write("refuses", "");
    send(&mut sm, json!({"type": "Quit", "finish_first": true})).await;
    assert_eq!(hive.asked(), ["intake bees --stop"]);
    sm.poll_relay().await;
    assert_eq!(shown(&sm)["after_task"], "Stop");
    assert_eq!(hive.asked(), [""; 0], "asked while the stop waits");
}

/// "Keep contributing" cannot lift the drain of docs, so its stop goes on.
#[tokio::test]
async fn a_stop_that_could_not_be_taken_back_takes_no_new_repairs() {
    let hive = Setup::new(&FEATURES);
    let mut sm = hive.with_two_tasks().await;
    send(&mut sm, json!({"type": "Quit", "relay": "docs", "finish_first": true})).await;
    hive.write("stays_drained", "docs\n");
    let refused = send(&mut sm, json!({"type": "KeepContributing"})).await;
    assert_eq!(refused.as_deref(), Some("RELAY_RESUME_FAILED"));
    assert_eq!(shown(&sm)["relays"][1]["after_task"], "Stop");
    sm.poll_relay().await;
    // The relays that take no repairs.
    let refusing = std::fs::read_to_string(hive.dir.path().join("intake")).unwrap();
    assert_eq!(refusing, "docs\n", "docs takes repairs while its stop waits; asked: {:?}", hive.asked());
}
