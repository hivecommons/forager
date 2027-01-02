//! Copies of one relay: each works on its own task, with the settings of the
//! relay. The service starts and ends them when the number changes.

mod captured_log;

use forager_core::hive::fake::FakeHiveClient;
use forager_core::hive::{Hive, HiveError, RelayModel, RelayStatus, RelayTask};
use forager_core::join::CONSENT_STATEMENT_NUMBER;
use forager_core::protocol::{AuthToken, Command};
use forager_core::service::socket::SocketConfig;
use forager_core::service::{ForagerService, ServiceCommand, ServiceOptions};
use forager_core::service::state_machine::named_start_refusal;
use forager_core::settings::shown_name;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use tokio::time::{Duration, timeout};

/// hivectl with the hive `bees` and its saved relay `docs`.
fn hivectl() -> Arc<FakeHiveClient> {
    let hive = FakeHiveClient::new();
    hive.add_joined_externally("bees", "https://hub.example.com");
    hive.set_active_profile("bees");
    let model = RelayModel { model: "claude-opus-5-5", effort: "high" };
    hive.hive_add_relay("bees", "docs", "claude", model).unwrap();
    // Each has a status of its own, so one that stops does not change another.
    for name in ["bees", "bees.2", "docs", "docs.2", "docs.3"] {
        hive.set_named_relay_status(name, hive.get_relay_status());
    }
    Arc::new(hive)
}

/// A service with its settings in `dir`, ready to start relays.
async fn service(hive: &Arc<FakeHiveClient>, dir: &Path) -> ForagerService {
    let settings = dir.join("settings.json");
    if !settings.exists() {
        let saved = json!({
            "start_at_login": false, "quota_reserve_percent": 20,
            "consent": {"statement": CONSENT_STATEMENT_NUMBER, "given_at": 1_798_000_000},
        });
        std::fs::write(&settings, saved.to_string()).unwrap();
    }
    let options = ServiceOptions { hive: Some(hive.clone()), settings_file: Some(settings) };
    let socket = tempfile::tempdir().unwrap().keep();
    let config = SocketConfig::in_dir(&socket, AuthToken::new());
    let service = ForagerService::start_with(config, options).await.unwrap();
    let checks = json!({
        "container_runtime": "Ok", "hivectl": "Ok", "github_signin": "Ok", "claude_signin": "Ok",
    });
    send(&service, json!({"type": "UpdateSetup", "checks": checks})).await.unwrap();
    // A command for a relay waits until the search at the start is over.
    let _ = send(&service, json!({"type": "AllowNewTasks"})).await;
    service
}

/// Send `command` as the window writes it, until no start is in its way. The
/// error is the text it was refused with.
async fn send(service: &ForagerService, command: Value) -> Result<(), String> {
    let command: Command = serde_json::from_value(command.clone())
        .unwrap_or_else(|e| panic!("the service does not know {command}: {e}"));
    for _ in 0..500 {
        match service.send_command(ServiceCommand::from(command.clone())).await {
            Err(e) if e.to_string().contains("START_IN_PROGRESS") => {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            done => return done.map_err(|e| e.to_string()),
        }
    }
    panic!("a start never ended");
}

fn copies(name: &str, copies: u32) -> Value {
    json!({"type": "EditRelay", "name": name, "copies": copies})
}

async fn state(service: &ForagerService) -> Value {
    serde_json::to_value(service.get_state().await).unwrap()
}

/// Wait until exactly the relays `names` run, in this order, and stay so.
async fn wait_for_relays(service: &ForagerService, names: &[&str]) -> Value {
    let running = |state: &Value| -> Vec<String> {
        let rows = state["relays"].as_array().cloned().unwrap_or_default();
        rows.iter().map(|row| row["name"].as_str().unwrap().to_string()).collect()
    };
    let mut same = 0;
    let waited = timeout(Duration::from_secs(10), async {
        while same < 10 {
            same = if running(&state(service).await) == names { same + 1 } else { 0 };
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    });
    if waited.await.is_err() {
        panic!("running: {:?}, wanted: {names:?}", running(&state(service).await));
    }
    state(service).await
}

/// The names given to `relay start` so far, each with its role.
fn started(hive: &FakeHiveClient) -> Vec<(String, Option<String>)> {
    hive.relay_starts()
}

fn with_task(mut status: RelayStatus) -> RelayStatus {
    status.status = "working".into();
    status.current_task = Some(RelayTask {
        repository: "example/repo".into(),
        issue_or_pr: "#1".into(),
        started_at: "2026-12-24T10:00:00Z".into(),
        hold_deadline: None,
    });
    status
}

#[tokio::test]
async fn a_relay_starts_with_its_copies_and_they_have_its_settings() {
    let dir = tempfile::tempdir().unwrap();
    let hive = hivectl();
    let service = service(&hive, dir.path()).await;
    let edit = json!({"type": "EditRelay", "name": "docs", "role": "reviewer",
        "limits": {"memory_gb": 7}, "copies": 3});
    send(&service, edit).await.unwrap();
    // Nothing runs yet, so nothing starts.
    assert_eq!(started(&hive), []);
    assert_eq!(state(&service).await["relay_copies"], json!({"docs": 3}));

    send(&service, json!({"type": "Start", "relay": "docs"})).await.unwrap();
    let now = wait_for_relays(&service, &["docs", "docs.2", "docs.3"]).await;
    let role = Some("reviewer".to_string());
    let all = ["docs", "docs.2", "docs.3"].map(|name| (name.to_string(), role.clone()));
    assert_eq!(started(&hive), all);
    assert!(hive.relay_start_limits().iter().all(|limits| limits.memory_gb == Some(7)));
    assert_eq!(now["started_limits"]["docs.3"], json!({"memory_gb": 7}));
    assert_eq!(now.get("copies_short"), None);
}

#[tokio::test]
async fn the_hives_own_relay_has_copies_with_its_model() {
    let dir = tempfile::tempdir().unwrap();
    let hive = hivectl();
    let service = service(&hive, dir.path()).await;
    send(&service, json!({"type": "Start"})).await.unwrap();
    wait_for_relays(&service, &["bees"]).await;
    // It runs, so the copy starts at once.
    let edit = json!({"type": "EditRelay", "name": "bees", "model": "claude-sonnet-5-5",
        "effort": "low", "copies": 2});
    send(&service, edit).await.unwrap();
    wait_for_relays(&service, &["bees", "bees.2"]).await;
    let model = Some(("claude-sonnet-5-5".to_string(), "low".to_string()));
    assert_eq!(hive.relay_start_models().last(), Some(&model));

    // The relay stops alone when it is named, and its copy goes on.
    let own = json!({"type": "Quit", "relay": "bees", "finish_first": false});
    send(&service, own).await.unwrap();
    assert_eq!(hive.relay_status("bees").unwrap().status, "stopped");
    assert_ne!(hive.relay_status("bees.2").unwrap().status, "stopped");
    // Without a name all of them stop.
    send(&service, json!({"type": "Quit", "finish_first": false})).await.unwrap();
    assert_eq!(hive.relay_status("bees.2").unwrap().status, "stopped");
}

#[tokio::test]
async fn fewer_copies_let_a_task_finish_first() {
    let dir = tempfile::tempdir().unwrap();
    let hive = hivectl();
    hive.set_named_relay_status("docs.3", with_task(hive.get_relay_status()));
    let service = service(&hive, dir.path()).await;
    send(&service, copies("docs", 3)).await.unwrap();
    send(&service, json!({"type": "Start", "relay": "docs"})).await.unwrap();
    wait_for_relays(&service, &["docs", "docs.2", "docs.3"]).await;

    send(&service, copies("docs", 1)).await.unwrap();
    let now = wait_for_relays(&service, &["docs", "docs.3"]).await;
    assert_eq!(now["relays"][1]["mode"], "Draining");
    assert_eq!(hive.relay_status("docs.2").unwrap().status, "stopped");
    assert_ne!(hive.relay_status("docs").unwrap().status, "stopped");
    // Asked for again before it is done, it goes on, and the other comes back.
    send(&service, copies("docs", 3)).await.unwrap();
    let now = wait_for_relays(&service, &["docs", "docs.3", "docs.2"]).await;
    assert_ne!(now["relays"][1]["mode"], "Draining");
}

#[tokio::test]
async fn a_copy_that_does_not_fit_is_not_started_and_the_state_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let hive = hivectl();
    // The relay itself has just started, and may use 4 GB of them.
    hive.set_free_memory_gb(7);
    captured_log::start();
    let service = service(&hive, dir.path()).await;
    send(&service, copies("docs", 3)).await.unwrap();
    send(&service, json!({"type": "Start", "relay": "docs"})).await.unwrap();
    let now = wait_for_relays(&service, &["docs"]).await;
    assert_eq!(
        now["copies_short"]["docs"],
        "docs 2 did not start: it may use 4 GB of memory, and this computer has room for 3 GB."
    );
    assert_eq!(
        captured_log::take(&["not started"]),
        ["INFO relay start of docs.2: not started, it may use 4 GB of memory and there is room for 3 GB"]
    );
    // With room, saving again starts them.
    hive.set_free_memory_gb(24);
    send(&service, copies("docs", 3)).await.unwrap();
    let now = wait_for_relays(&service, &["docs", "docs.2", "docs.3"]).await;
    assert_eq!(now.get("copies_short"), None);
}

/// A container that has just started uses little of the memory it may use, so
/// what the computer has free hardly changes between two starts.
#[tokio::test]
async fn as_many_copies_start_as_have_room_for_what_they_may_use() {
    let dir = tempfile::tempdir().unwrap();
    let hive = hivectl();
    hive.set_free_memory_gb(24);
    let service = service(&hive, dir.path()).await;
    let eight = json!({"type": "EditRelay", "name": "docs", "limits": {"memory_gb": 7}, "copies": 8});
    send(&service, eight.clone()).await.unwrap();
    send(&service, json!({"type": "Start", "relay": "docs"})).await.unwrap();
    // The relay is one of the three that have room.
    let now = wait_for_relays(&service, &["docs", "docs.2", "docs.3"]).await;
    assert_eq!(
        now["copies_short"]["docs"],
        "docs 4 did not start: it may use 7 GB of memory, and this computer has room for 3 GB."
    );
    // It runs and has its memory already, so there is room for three copies.
    send(&service, json!({"type": "Quit", "finish_first": false})).await.unwrap();
    send(&service, copies("docs", 1)).await.unwrap();
    send(&service, json!({"type": "Start", "relay": "docs"})).await.unwrap();
    wait_for_relays(&service, &["docs"]).await;
    send(&service, eight).await.unwrap();
    wait_for_relays(&service, &["docs", "docs.2", "docs.3", "docs.4"]).await;
}

#[tokio::test]
async fn a_copy_that_still_works_needs_no_more_room() {
    let dir = tempfile::tempdir().unwrap();
    let hive = hivectl();
    hive.set_named_relay_status("docs.2", with_task(hive.get_relay_status()));
    let service = service(&hive, dir.path()).await;
    send(&service, copies("docs", 2)).await.unwrap();
    send(&service, json!({"type": "Start", "relay": "docs"})).await.unwrap();
    wait_for_relays(&service, &["docs", "docs.2"]).await;
    hive.set_free_memory_gb(0);
    send(&service, copies("docs", 1)).await.unwrap();
    assert_eq!(state(&service).await["relays"][1]["mode"], "Draining");
    send(&service, copies("docs", 2)).await.unwrap();
    let now = wait_for_relays(&service, &["docs", "docs.2"]).await;
    assert_ne!(now["relays"][1]["mode"], "Draining");
    assert_eq!(now.get("copies_short"), None);
}

/// The page says that the other settings apply the next time a copy starts.
#[tokio::test]
async fn a_saved_setting_brings_back_no_copy_that_was_stopped() {
    let dir = tempfile::tempdir().unwrap();
    let hive = hivectl();
    hive.set_named_relay_status("docs.2", with_task(hive.get_relay_status()));
    let service = service(&hive, dir.path()).await;
    send(&service, copies("docs", 3)).await.unwrap();
    send(&service, json!({"type": "Start", "relay": "docs"})).await.unwrap();
    wait_for_relays(&service, &["docs", "docs.2", "docs.3"]).await;

    let save = |role: &str| json!({"type": "EditRelay", "name": "docs", "role": role, "copies": 3});
    let stop = |finish| json!({"type": "Quit", "relay": "docs.2", "finish_first": finish});
    send(&service, stop(true)).await.unwrap();
    send(&service, save("reviewer")).await.unwrap();
    let now = wait_for_relays(&service, &["docs", "docs.2", "docs.3"]).await;
    assert_eq!(now["relays"][1]["after_task"], "Stop", "the stop was taken back");
    send(&service, stop(false)).await.unwrap();
    send(&service, save("fixer")).await.unwrap();
    wait_for_relays(&service, &["docs", "docs.3"]).await;

    // A copy that is missing by itself comes back, and only that one.
    hive.relay_stop("docs.3").unwrap();
    tokio::time::pause();
    tokio::time::sleep(Duration::from_secs(40)).await;
    tokio::time::resume();
    let now = wait_for_relays(&service, &["docs"]).await;
    assert!(now["copies_short"]["docs"].is_string(), "{now}");
    send(&service, save("reviewer")).await.unwrap();
    let now = wait_for_relays(&service, &["docs", "docs.3"]).await;
    assert_eq!(now.get("copies_short"), None);
    // A higher number, or a new start of the relay, brings all of them back.
    send(&service, copies("docs", 4)).await.unwrap();
    wait_for_relays(&service, &["docs", "docs.3", "docs.2", "docs.4"]).await;
    send(&service, stop(false)).await.unwrap();
    send(&service, json!({"type": "Start", "relay": "docs"})).await.unwrap();
    wait_for_relays(&service, &["docs", "docs.3", "docs.4", "docs.2"]).await;
}

/// A tool without a usage reading ends after the number of tasks that was
/// chosen. A start gives it as many again.
#[tokio::test]
async fn a_saved_setting_gives_no_new_tasks_to_a_copy_that_took_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let hive = hivectl();
    let service = service(&hive, dir.path()).await;
    send(&service, json!({"type": "SetTool", "tool": "pi"})).await.unwrap();
    let says = |name: &str, status: &str, tasks: Value| {
        let mut now = serde_json::to_value(hive.get_relay_status()).unwrap();
        (now["status"], now["quota"], now["tasks"]) = (json!(status), Value::Null, tasks);
        hive.set_named_relay_status(name, serde_json::from_value(now).unwrap());
    };
    for name in ["bees", "bees.2"] {
        says(name, "ready", json!({"taken": 0, "limit": 3, "done": false}));
    }
    send(&service, copies("bees", 2)).await.unwrap();
    send(&service, json!({"type": "Start"})).await.unwrap();
    wait_for_relays(&service, &["bees", "bees.2"]).await;
    tokio::time::pause();
    says("bees.2", "idle", json!({"taken": 3, "limit": 3, "done": true}));
    tokio::time::sleep(Duration::from_secs(20)).await;
    says("bees.2", "stopped", Value::Null);
    tokio::time::sleep(Duration::from_secs(40)).await;
    tokio::time::resume();
    wait_for_relays(&service, &["bees"]).await;

    says("bees.2", "ready", json!({"taken": 0, "limit": 3, "done": false}));
    let role = json!({"type": "EditRelay", "name": "bees", "role": "reviewer", "copies": 2});
    send(&service, role).await.unwrap();
    wait_for_relays(&service, &["bees"]).await;
    assert_eq!(started(&hive).len(), 2, "the copy got three more tasks");
}

#[tokio::test]
async fn why_copies_are_missing_is_not_said_of_a_relay_that_is_stopped() {
    let dir = tempfile::tempdir().unwrap();
    let hive = hivectl();
    hive.set_free_memory_gb(3);
    let service = service(&hive, dir.path()).await;
    send(&service, copies("bees", 2)).await.unwrap();
    send(&service, json!({"type": "Start"})).await.unwrap();
    let now = wait_for_relays(&service, &["bees"]).await;
    assert!(now["copies_short"]["bees"].is_string(), "{now}");
    send(&service, json!({"type": "Quit", "finish_first": false})).await.unwrap();
    assert_eq!(state(&service).await.get("copies_short"), None);
}

#[tokio::test]
async fn a_number_that_cannot_run_is_refused_and_nothing_is_saved() {
    let dir = tempfile::tempdir().unwrap();
    let hive = hivectl();
    let long = "a-relay-with-a-name-of-31-chars";
    let model = RelayModel { model: "claude-opus-5-5", effort: "high" };
    hive.hive_add_relay("bees", long, "claude", model).unwrap();
    let service = service(&hive, dir.path()).await;
    for (command, why) in [
        (copies("docs", 0), "INVALID_COPIES"),
        (copies("docs", 33), "INVALID_COPIES"),
        (copies(long, 2), "INVALID_COPIES"),
    ] {
        let refused = send(&service, command.clone()).await.unwrap_err();
        assert!(refused.contains(why), "{command}: {refused}");
    }
    let mut old = hive.capabilities().unwrap();
    old.hivectl_relay_copies = false;
    hive.set_capabilities(old);
    let refused = send(&service, copies("docs", 2)).await.unwrap_err();
    assert!(refused.contains("Update hivectl"), "{refused}");
    assert_eq!(state(&service).await.get("relay_copies"), None);
}

/// A copy has the settings of its relay, so there is nothing to change on it.
/// hivectl would take the name for a hive that is called the same.
#[tokio::test]
async fn a_copy_has_no_settings_of_its_own_to_change() {
    let dir = tempfile::tempdir().unwrap();
    let hive = hivectl();
    let service = service(&hive, dir.path()).await;
    let before = state(&service).await;
    let edit = json!({"type": "EditRelay", "name": "docs.2", "role": "reviewer",
        "model": "claude-haiku-5-5", "effort": "low", "limits": {"cpus": 1}});
    let refused = send(&service, edit.clone()).await.unwrap_err();
    assert!(refused.contains("No relay named docs 2 is saved"), "{refused}");

    hive.add_joined_externally("docs.2", "https://other.example.com");
    let refused = send(&service, edit).await.unwrap_err();
    assert!(refused.contains("docs.2 is the name of the joined hive docs.2"), "{refused}");
    let refused = send(&service, copies("docs", 2)).await.unwrap_err();
    assert!(refused.contains("INVALID_COPIES"), "{refused}");
    assert_eq!(state(&service).await, before);
    let docs = hive.joined_hives().unwrap()[0].relay_models["docs"].clone();
    assert_eq!((docs.model.as_str(), docs.effort.as_str()), ("claude-opus-5-5", "high"));
}

#[tokio::test]
async fn copies_come_back_after_a_restart_and_go_with_their_relay() {
    let dir = tempfile::tempdir().unwrap();
    let hive = hivectl();
    let lost = service(&hive, dir.path()).await;
    send(&lost, copies("docs", 2)).await.unwrap();
    send(&lost, json!({"type": "Start", "relay": "docs"})).await.unwrap();
    wait_for_relays(&lost, &["docs", "docs.2"]).await;
    drop(lost);

    let next = service(&hive, dir.path()).await;
    wait_for_relays(&next, &["docs", "docs.2"]).await;
    assert_eq!(hive.relay_start_calls(), 2, "a relay was started again");
    send(&next, json!({"type": "RemoveRelay", "name": "docs"})).await.unwrap();
    let now = wait_for_relays(&next, &[]).await;
    assert_eq!(hive.relay_status("docs.2").unwrap().status, "stopped");
    assert_eq!(now.get("relay_copies"), None);
}

#[tokio::test]
async fn a_copy_taken_away_before_a_restart_stops_after_its_task() {
    // What hivectl says of the copy to the next service: the drain never
    // reached it, it still finishes its task, or it finished it meanwhile.
    for (said, idle_reason) in [("working", None), ("draining", None), ("idle", Some("drained"))] {
        let dir = tempfile::tempdir().unwrap();
        let hive = hivectl();
        hive.set_named_relay_status("docs.3", with_task(hive.get_relay_status()));
        // A runtime of its own ends every task of the service with it, as a
        // crash does. A service that is only dropped keeps polling.
        std::thread::scope(|scope| {
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build();
            scope.spawn(|| {
                runtime.unwrap().block_on(async {
                    let lost = service(&hive, dir.path()).await;
                    send(&lost, copies("docs", 3)).await.unwrap();
                    send(&lost, json!({"type": "Start", "relay": "docs"})).await.unwrap();
                    wait_for_relays(&lost, &["docs", "docs.2", "docs.3"]).await;
                    send(&lost, copies("docs", 1)).await.unwrap();
                    wait_for_relays(&lost, &["docs", "docs.3"]).await;
                });
            });
        });
        let mut status = with_task(hive.get_relay_status());
        (status.status, status.idle_reason) = (said.into(), idle_reason.map(String::from));
        if said == "idle" {
            status.current_task = None;
        }
        hive.set_named_relay_status("docs.3", status.clone());

        let next = service(&hive, dir.path()).await;
        // One with a task stays for it. One without stops at the next poll.
        if status.current_task.is_some() {
            let now = wait_for_relays(&next, &["docs", "docs.3"]).await;
            assert_eq!(now["relays"][1]["mode"], "Draining", "{said}");
            assert_eq!(now["relays"][1]["after_task"], "Stop", "{said}");
            (status.status, status.current_task) = ("idle".into(), None);
            hive.set_named_relay_status("docs.3", status);
        }
        tokio::time::pause();
        tokio::time::sleep(Duration::from_secs(40)).await;
        tokio::time::resume();
        wait_for_relays(&next, &["docs"]).await;
        assert_eq!(hive.relay_status("docs.3").unwrap().status, "stopped", "{said}");
    }
}

#[tokio::test]
async fn a_copy_that_cannot_start_ends_the_row_of_starts() {
    let dir = tempfile::tempdir().unwrap();
    let hive = hivectl();
    let service = service(&hive, dir.path()).await;
    send(&service, json!({"type": "Start", "relay": "docs"})).await.unwrap();
    wait_for_relays(&service, &["docs"]).await;
    hive.set_fail("relay_start", HiveError::Other("no such image".into()));
    send(&service, copies("docs", 3)).await.unwrap();
    let short = timeout(Duration::from_secs(10), async {
        loop {
            if let Some(text) = state(&service).await["copies_short"]["docs"].as_str() {
                return text.to_string();
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    });
    let short = short.await.expect("the state does not say why");
    assert!(short.starts_with("docs 2 did not start: "), "{short}");
    assert_eq!(started(&hive).len(), 2, "the third was tried too");
}

#[test]
fn only_a_copy_is_shown_with_a_space() {
    assert_eq!(shown_name("docs.2"), "docs 2");
    assert_eq!(shown_name("docs.32"), "docs 32");
    for name in ["docs", "docs.1", "docs.02", "docs.33", "docs-2", ".2", "docs.x"] {
        assert_eq!(shown_name(name), name);
    }
}

#[tokio::test]
async fn what_is_refused_names_a_copy_as_the_pages_do() {
    let dir = tempfile::tempdir().unwrap();
    let hive = hivectl();
    let service = service(&hive, dir.path()).await;
    send(&service, json!({"type": "Start", "relay": "docs"})).await.unwrap();
    wait_for_relays(&service, &["docs"]).await;
    let refused = send(&service, json!({"type": "Pause", "relay": "docs.3"})).await.unwrap_err();
    assert!(refused.contains("No relay named docs 3 is running under Forager"), "{refused}");
    let refused = named_start_refusal(hive.as_ref(), "bees", "scan.2").unwrap();
    assert_eq!(refused, "scan 2 is not one of bees's saved relays");

    // The start of the copy takes long, because an image is downloaded first.
    hive.set_delay("relay_start", Duration::from_millis(100));
    let stderr = "Error: start relay docs.2: the relay wrote no status within 10s; \
        its supervisor is still starting it; see relay-launch.log\n\
        Pulling ghcr.io/hivecommons/hive-contributor:candidate (podman)...\n";
    hive.set_fail(
        "relay_start",
        HiveError::HivectlFailed {
            command: "hivectl relay start docs.2".into(),
            code: 1,
            stderr: stderr.into(),
        },
    );
    send(&service, copies("docs", 2)).await.unwrap();
    // The state says a start is under way from the moment it was asked for;
    // what is refused below is the download, so that is what is waited for.
    let starts = timeout(Duration::from_secs(10), async {
        while state(&service).await["starting"]["downloading"] != json!(true) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    });
    starts.await.expect("the copy never starts");
    let direct = |command: Value| {
        let command: Command = serde_json::from_value(command).unwrap();
        service.send_command(ServiceCommand::from(command))
    };
    let refused = direct(json!({"type": "Start", "relay": "docs"})).await.unwrap_err().to_string();
    assert!(refused.contains("Forager is still starting the relay docs 2."), "{refused}");
    hive.set_fail("relay_stop", HiveError::Other("the relay does not stop".into()));
    let stop = json!({"type": "Quit", "relay": "docs.2", "finish_first": false});
    let refused = direct(stop).await.unwrap_err().to_string();
    assert!(refused.contains("The relay docs 2 could not be stopped."), "{refused}");
}
