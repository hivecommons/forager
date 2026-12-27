//! The log says when a relay is started and stopped, and who asked for it. A
//! window that merely closed its connection is no warning.

mod captured_log;

use forager_core::hive::fake::FakeHiveClient;
use forager_core::hive::{HiveError, RelayQuota, RelayStatus, RelayTask};
use forager_core::join::CONSENT_STATEMENT_NUMBER;
use forager_core::protocol::{AuthToken, Command, CommandExt, PROTOCOL_VERSION};
use forager_core::service::client::ServiceClient;
use forager_core::service::socket::SocketConfig;
use forager_core::service::state_machine::ServiceStateMachine;
use forager_core::service::{ForagerService, ServiceCommand, ServiceOptions};
use forager_core::state::{CheckResult, SetupPrerequisites};
use std::sync::Arc;
use tokio::io::AsyncWriteExt;
use tokio::net::UnixStream;
use tokio::time::{Duration, timeout};

fn starts_and_stops() -> Vec<String> {
    captured_log::take(&["relay start", "relay stop"])
}

fn checks() -> SetupPrerequisites {
    SetupPrerequisites {
        container_runtime: CheckResult::Ok,
        hivectl: CheckResult::Ok,
        github_signin: CheckResult::Ok,
        claude_signin: CheckResult::Ok,
    }
}

async fn send(machine: &mut ServiceStateMachine, command: ServiceCommand) {
    machine.handle_command(command).await.unwrap();
}

/// A machine that has joined `bees` with consent and starts no relay yet.
async fn joined_machine(hive: &Arc<FakeHiveClient>) -> ServiceStateMachine {
    captured_log::start();
    let (shutdown, _) = tokio::sync::broadcast::channel(16);
    let mut machine =
        ServiceStateMachine::new(AuthToken::new(), shutdown).with_hive(hive.clone());
    send(&mut machine, ServiceCommand::UpdateSetup { checks: checks() }).await;
    let join = ServiceCommand::JoinHive {
        hub: "https://hub.example.com".into(),
        address: None,
        hive: "bees".into(),
    };
    send(&mut machine, join).await;
    let consent = ServiceCommand::GiveConsent { statement: CONSENT_STATEMENT_NUMBER };
    send(&mut machine, consent).await;
    machine
}

/// The status of a relay that works on a task, or waits without one.
fn status(hive: &Arc<FakeHiveClient>, status: &str, task: bool) -> RelayStatus {
    RelayStatus {
        status: status.into(),
        current_task: task.then(|| RelayTask {
            repository: "example/repo".into(),
            issue_or_pr: "7".into(),
            started_at: "2026-01-01T00:00:00Z".into(),
            hold_deadline: None,
        }),
        ..hive.get_relay_status()
    }
}

/// [`joined_machine`] with the hive's own relay started and at work.
async fn working_machine(hive: &Arc<FakeHiveClient>) -> ServiceStateMachine {
    let mut machine = joined_machine(hive).await;
    send(&mut machine, ServiceCommand::Start).await;
    hive.set_relay_status(status(hive, "working", true));
    machine.poll_relay().await;
    machine
}

/// Add and start the relay `scout`, which then works on a task.
async fn start_scout(machine: &mut ServiceStateMachine, hive: &Arc<FakeHiveClient>) {
    let add = ServiceCommand::AddRelay {
        name: "scout".into(),
        role: None,
        model: String::new(),
        effort: String::new(),
        tool: None,
    };
    send(machine, add).await;
    hive.set_named_relay_status("scout", status(hive, "working", true));
    send(machine, ServiceCommand::StartNamed { name: "scout".into() }).await;
}

#[tokio::test]
async fn a_start_is_logged_when_it_is_asked_for_and_when_it_is_done() {
    let hive = Arc::new(FakeHiveClient::new());
    let mut machine = joined_machine(&hive).await;
    let model = ServiceCommand::SetModel {
        hive: "bees".into(),
        model: "claude-opus-5-5".into(),
        effort: "high".into(),
    };
    send(&mut machine, model).await;
    send(&mut machine, ServiceCommand::Start).await;
    assert_eq!(
        starts_and_stops(),
        [
            "INFO relay start: asked for, model claude-opus-5-5, effort high",
            "INFO relay start: done",
        ]
    );
}

#[tokio::test]
async fn a_start_that_does_not_happen_leaves_one_line_that_says_so() {
    let hive = Arc::new(FakeHiveClient::new());
    let mut machine = joined_machine(&hive).await;
    // Refused before hivectl is asked: this is the name of the hive's own relay.
    send(&mut machine, ServiceCommand::StartNamed { name: "bees".into() }).await;
    assert_eq!(starts_and_stops(), ["INFO relay start of bees: refused, RELAY_EXISTS"]);

    // hivectl fails: the warning that was there before is the only one.
    hive.set_fail("relay_start", HiveError::Other("boom".into()));
    send(&mut machine, ServiceCommand::Start).await;
    let lines = starts_and_stops();
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert_eq!(lines[0], "INFO relay start: asked for");
    assert!(lines[1].starts_with("WARN relay start refused: "), "{lines:?}");
}

#[tokio::test]
async fn a_stop_that_hands_the_task_back_says_so() {
    let hive = Arc::new(FakeHiveClient::new());
    let mut machine = working_machine(&hive).await;
    starts_and_stops();
    send(&mut machine, ServiceCommand::Quit { finish_first: false }).await;
    assert_eq!(
        starts_and_stops(),
        [
            "INFO relay stop: asked for, a task it holds is handed back",
            "INFO relay stop: done",
        ]
    );
}

#[tokio::test]
async fn a_stop_that_finishes_the_task_first_says_so_once() {
    let hive = Arc::new(FakeHiveClient::new());
    let mut machine = working_machine(&hive).await;
    starts_and_stops();
    for _ in 0..2 {
        send(&mut machine, ServiceCommand::Quit { finish_first: true }).await;
        machine.poll_relay().await;
    }
    assert_eq!(starts_and_stops(), ["INFO relay stop: asked for, its task is finished first"]);

    hive.set_relay_status(status(&hive, "draining", false));
    machine.poll_relay().await;
    machine.poll_relay().await;
    assert_eq!(starts_and_stops(), ["INFO relay stop: done"]);
}

#[tokio::test]
async fn a_named_relays_lines_carry_its_name() {
    let hive = Arc::new(FakeHiveClient::new());
    let mut machine = joined_machine(&hive).await;
    start_scout(&mut machine, &hive).await;
    assert_eq!(
        starts_and_stops(),
        ["INFO relay start of scout: asked for", "INFO relay start of scout: done"]
    );

    let quit = |finish_first| ServiceCommand::QuitNamed { name: "scout".into(), finish_first };
    send(&mut machine, quit(true)).await;
    send(&mut machine, quit(false)).await;
    assert_eq!(
        starts_and_stops(),
        [
            "INFO relay stop of scout: asked for, its task is finished first",
            "INFO relay stop of scout: asked for, a task it holds is handed back",
            "INFO relay stop of scout: done",
        ]
    );
}

#[tokio::test]
async fn quitting_forager_logs_each_relays_stop_once() {
    let hive = Arc::new(FakeHiveClient::new());
    let mut machine = working_machine(&hive).await;
    start_scout(&mut machine, &hive).await;
    starts_and_stops();

    let exit = || ServiceCommand::Exit { finish_first: true, anyway: false };
    send(&mut machine, exit()).await;
    send(&mut machine, exit()).await;
    machine.poll_relay().await;
    hive.set_relay_status(status(&hive, "draining", false));
    hive.set_named_relay_status("scout", status(&hive, "draining", false));
    machine.poll_relay().await;
    assert!(machine.leaving());
    send(&mut machine, ServiceCommand::StopForShutdown).await;
    assert_eq!(
        starts_and_stops(),
        [
            "INFO relay stop: asked for, its task is finished first",
            "INFO relay stop of scout: asked for, its task is finished first",
            "INFO relay stop: done",
            "INFO relay stop of scout: done",
        ]
    );
}

#[tokio::test]
async fn a_stop_forager_makes_by_itself_says_it_was_foragers() {
    // The service ends without the contributor asking.
    let hive = Arc::new(FakeHiveClient::new());
    let mut machine = working_machine(&hive).await;
    starts_and_stops();
    send(&mut machine, ServiceCommand::StopForShutdown).await;
    assert_eq!(
        starts_and_stops(),
        [
            "INFO relay stop: asked for by Forager because its service is ending, a task it holds is handed back",
            "INFO relay stop: done",
        ]
    );

    // The reserve is reached and the relay cannot be held.
    let hive = Arc::new(FakeHiveClient::new());
    let mut machine = working_machine(&hive).await;
    starts_and_stops();
    let mut spent = status(&hive, "working", true);
    spent.quota = Some(RelayQuota {
        source: "automatic".into(),
        left_percent: Some(15),
        ..RelayQuota::default()
    });
    hive.set_relay_status(spent);
    hive.set_fail("relay_drain", HiveError::Other("boom".into()));
    machine.poll_relay().await;
    assert_eq!(starts_and_stops(), ["INFO relay stop: done by Forager, QUOTA_RESERVE_REACHED"]);

    // The relay ended without Forager.
    let hive = Arc::new(FakeHiveClient::new());
    let mut machine = working_machine(&hive).await;
    starts_and_stops();
    hive.set_relay_status(status(&hive, "stopped", false));
    machine.poll_relay().await;
    assert_eq!(starts_and_stops(), ["INFO relay stop: done, it was no longer running"]);
}

/// The lines about a client whose connection ended with an error, once there
/// is one.
async fn connection_errors() -> Vec<String> {
    timeout(Duration::from_secs(10), async {
        loop {
            let lines = captured_log::take(&["Client"]);
            if !lines.is_empty() {
                return lines;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("no line about the client")
}

#[tokio::test]
async fn a_client_that_went_away_is_no_warning_and_another_error_still_is() {
    captured_log::start();
    let dir = tempfile::tempdir().unwrap();
    let service = ForagerService::start_with(
        SocketConfig::in_dir(dir.path(), AuthToken::new()),
        ServiceOptions::default(),
    )
    .await
    .unwrap();

    // It closes its connection before the service has answered it.
    let hello = Command::Hello {
        version: PROTOCOL_VERSION,
        token: service.auth_token().to_string(),
    };
    let hello = hello.to_line().unwrap();
    let mut client = UnixStream::connect(dir.path().join("socket")).await.unwrap();
    client.write_all(hello.as_bytes()).await.unwrap();
    drop(client);
    assert_eq!(connection_errors().await, ["DEBUG Client went away: Broken pipe (os error 32)"]);

    // It closes its connection with an answer it has not read.
    let mut client = UnixStream::connect(dir.path().join("socket")).await.unwrap();
    client.write_all(hello.as_bytes()).await.unwrap();
    client.readable().await.unwrap();
    drop(client);
    assert_eq!(
        connection_errors().await,
        ["DEBUG Client went away: Connection reset by peer (os error 104)"]
    );

    // A client that sends what is no text.
    let mut broken = UnixStream::connect(dir.path().join("socket")).await.unwrap();
    broken.write_all(b"\xff\n").await.unwrap();
    let lines = connection_errors().await;
    assert!(lines[0].starts_with("WARN Client handler error: "), "{lines:?}");

    // The service still answers.
    ServiceClient::connect(dir.path()).await.unwrap();
    service.shutdown().await.unwrap();
}
