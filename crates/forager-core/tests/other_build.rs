//! A window that starts replaces a background service another build of Forager
//! left running, as an update does, and nothing is lost on the way.

use forager_core::Reason;
use forager_core::hive::fake::FakeHiveClient;
use forager_core::hive::{Hive, RelayTask};
use forager_core::join::CONSENT_STATEMENT_NUMBER;
use forager_core::protocol::{AuthToken, Event, EventExt, MIN_PROTOCOL_VERSION};
use forager_core::service::client::{HelloOutcome, ServiceClient, say_hello};
use forager_core::service::socket::SocketConfig;
use forager_core::service::state_machine::ServiceStateMachine;
use forager_core::service::{ForagerService, ServiceOptions, replace_other_build_in};
use forager_core::version::build_id;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::time::{Duration, timeout};

fn settings_file() -> String {
    r#"{"start_at_login":false,"quota_reserve_percent":35,
    "consent":{"statement":NUMBER,"given_at":1798000000},
    "consent_records":{"bees/claude":true},"relay_roles":{"bees":"reviewer"},
    "relay_tools":{"tests":"codex"}}"#
        .replace("NUMBER", &CONSENT_STATEMENT_NUMBER.to_string())
}

/// A service in `dir` whose relay works on a task.
async fn working_service(dir: &Path, hive: &Arc<FakeHiveClient>) -> ForagerService {
    let options = ServiceOptions {
        hive: Some(hive.clone()),
        settings_file: Some(dir.join("settings.json")),
    };
    ForagerService::start_with(SocketConfig::in_dir(dir, AuthToken::new()), options)
        .await
        .unwrap()
}

/// Connect to the service in `dir` and wait until `reached` holds.
async fn wait_for(dir: &Path, reached: impl Fn(&ServiceClient) -> bool) -> ServiceClient {
    timeout(Duration::from_secs(10), async {
        let mut client = ServiceClient::connect(dir).await.unwrap();
        while !reached(&client) {
            client
                .next_event()
                .await
                .unwrap()
                .expect("the service ended");
        }
        client
    })
    .await
    .expect("the service did not get there")
}

fn hive_with_a_working_relay() -> Arc<FakeHiveClient> {
    let hive = Arc::new(FakeHiveClient::new());
    hive.add_joined_externally("bees", "https://hub.example.com");
    hive.set_active_profile("bees");
    hive.start_relay_externally("bees");
    let mut status = hive.get_relay_status();
    status.status = "working".into();
    status.idle_reason = None;
    status.current_task = Some(RelayTask {
        repository: "owner/repo".into(),
        issue_or_pr: "7".into(),
        started_at: "2026-12-24T00:00:00Z".into(),
        hold_deadline: None,
    });
    hive.set_relay_status(status);
    hive
}

#[tokio::test]
async fn a_window_of_another_build_replaces_the_service_and_its_task_goes_back() {
    let dir = tempfile::tempdir().unwrap();
    let settings = dir.path().join("settings.json");
    std::fs::write(&settings, settings_file()).unwrap();
    let hive = hive_with_a_working_relay();
    let service = working_service(dir.path(), &hive).await;
    wait_for(dir.path(), |client| client.state().task.is_some()).await;

    replace_other_build_in(dir.path(), &settings, Some("another build"))
        .await
        .unwrap();
    assert!(
        matches!(say_hello(dir.path()).await, HelloOutcome::NotRunning),
        "the service of the other build still runs"
    );
    // `hivectl relay stop` gives the task back to the hive.
    assert_eq!(hive.relay_status("bees").unwrap().status, "stopped");
    service.shutdown_gracefully().await.unwrap();

    // The window's own service says that lending stopped, and how to go on.
    hive.set_relay_started(false);
    let service = working_service(dir.path(), &hive).await;
    let client = wait_for(dir.path(), |client| client.state().hive.is_some()).await;
    assert_eq!(
        client.state().reason,
        Some(Reason::lending_paused_after_restart())
    );
    service.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_service_of_the_same_build_is_left_alone() {
    assert!(
        build_id().is_some(),
        "this build cannot be told from another"
    );
    let dir = tempfile::tempdir().unwrap();
    let settings = dir.path().join("settings.json");
    std::fs::write(&settings, settings_file()).unwrap();
    let hive = hive_with_a_working_relay();
    let service = working_service(dir.path(), &hive).await;
    wait_for(dir.path(), |client| client.state().task.is_some()).await;

    replace_other_build_in(dir.path(), &settings, build_id())
        .await
        .unwrap();
    assert!(matches!(say_hello(dir.path()).await, HelloOutcome::Running));
    assert_eq!(hive.relay_status("bees").unwrap().status, "working");
    service.shutdown().await.unwrap();
}

/// Stand in for a service from before builds had names, in the state `shown`.
/// Returns the version each Hello named.
async fn replace_a_service_without_a_build_name(dir: &Path, shown: Value) -> Vec<u32> {
    std::fs::write(dir.join("settings.json"), settings_file()).unwrap();
    std::fs::write(dir.join("token"), "a-token").unwrap();
    let listener = tokio::net::UnixListener::bind(dir.join("socket")).unwrap();
    let old = tokio::spawn(async move {
        let mut versions = Vec::new();
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let (rd, mut wr) = stream.into_split();
            let hello = BufReader::new(rd)
                .lines()
                .next_line()
                .await
                .unwrap()
                .unwrap();
            let hello: Value = serde_json::from_str(&hello).unwrap();
            assert_eq!(hello["token"], "a-token");
            versions.push(hello["version"].as_u64().unwrap() as u32);
            if versions.last() != Some(&MIN_PROTOCOL_VERSION) {
                let refusal = Event::VersionMismatch {
                    min_version: MIN_PROTOCOL_VERSION,
                    max_version: MIN_PROTOCOL_VERSION,
                };
                wr.write_all(refusal.to_line().unwrap().as_bytes())
                    .await
                    .unwrap();
                return versions;
            }
            wr.write_all(format!("{shown}\n").as_bytes()).await.unwrap();
        }
    });
    replace_other_build_in(dir, &dir.join("settings.json"), Some("this build"))
        .await
        .unwrap();
    timeout(Duration::from_secs(5), old)
        .await
        .expect("the service was not asked to end")
        .unwrap()
}

#[tokio::test]
async fn an_older_service_is_replaced_and_the_next_one_knows_which_relays_ran() {
    let working = json!({"hive_name": "bees", "status": "working"});
    let stopped = json!({"hive_name": "bees", "status": "stopped"});
    let cases = [
        ("lending", json!({"relay": working}), Some("bees"), json!(null)),
        (
            "only a named relay",
            json!({"relays": [{"name": "docs", "relay": working}]}),
            None,
            json!({"docs": "claude"}),
        ),
        (
            "all but one",
            json!({"relay": working, "relays": [
                {"name": "bees", "relay": working},
                {"name": "docs", "relay": working},
                {"name": "scan", "relay": stopped},
                {"name": "tests", "relay": working},
            ]}),
            Some("bees"),
            json!({"docs": "claude", "tests": "codex"}),
        ),
        ("stopped", json!({"relay": stopped}), None, json!(null)),
        ("never started", json!({}), None, json!(null)),
        (
            "stops after its task",
            json!({"relay": working, "after_task": "Stop", "relays": [
                {"name": "bees", "relay": working},
                {"name": "docs", "relay": working},
            ]}),
            None,
            json!(null),
        ),
    ];
    for (what, shown, lending_for, named_running) in cases {
        let dir = tempfile::tempdir().unwrap();
        let state = ServiceStateMachine::initial_state();
        let mut answer = serde_json::to_value(Event::Reply(state)).unwrap();
        answer["protocol"] = MIN_PROTOCOL_VERSION.into();
        answer["hive"] = json!({"hive_name": "bees"});
        // A value this build does not know must not get in the way.
        answer["reason"] = json!({"code": "FROM_ANOTHER_BUILD"});
        for (field, value) in shown.as_object().unwrap() {
            answer[field] = value.clone();
        }
        let versions = replace_a_service_without_a_build_name(dir.path(), answer).await;
        assert_eq!(
            versions,
            [MIN_PROTOCOL_VERSION, MIN_PROTOCOL_VERSION + 1],
            "{what}"
        );

        let saved = std::fs::read_to_string(dir.path().join("settings.json")).unwrap();
        let saved: Value = serde_json::from_str(&saved).unwrap();
        assert_eq!(saved["lending_for"].as_str(), lending_for, "{what}");
        assert_eq!(saved["named_running"], named_running, "{what}");
        assert_eq!(saved["consent_records"]["bees/claude"], true, "{what}");
        assert_eq!(saved["relay_roles"]["bees"], "reviewer", "{what}");
        assert_eq!(saved["quota_reserve_percent"], 35, "{what}");
    }
}
