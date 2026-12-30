//! Commands that arrive while the service, just started, still looks for a
//! relay that is already running.

use forager_core::hive::fake::FakeHiveClient;
use forager_core::hive::{
    Admission, Hive, HiveError, HiveListing, JoinedHive, RelayModel, RelayStatus, RelayTask,
};
use forager_core::join::CONSENT_STATEMENT_NUMBER;
use forager_core::protocol::AuthToken;
use forager_core::service::client::ServiceClient;
use forager_core::service::socket::SocketConfig;
use forager_core::service::{ForagerService, ServiceCommand, ServiceOptions};
use forager_core::state::{Capabilities, CheckResult, HiveRef, SetupPrerequisites};
use serde_json::{Value, json};
use std::future::{Future, ready};
use std::path::Path;
use std::pin::Pin;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::time::{Duration, timeout};

const STARTING_UP: &str =
    "Forager is still starting up. Try again in a moment. (START_IN_PROGRESS)";
const STARTING_THE_RELAY: &str =
    "Forager is still starting the relay. Try again in a moment. (START_IN_PROGRESS)";
const QUITTING: &str = "Forager is quitting (QUITTING)";

/// A hive whose hivectl does not answer `capabilities`, the first thing the
/// search for a relay and every relay start ask, until the test lets it.
struct HeldHive {
    inner: FakeHiveClient,
    /// Tells the test that `capabilities` was asked.
    asked: Mutex<Sender<()>>,
    /// One message lets one answer through; without a sender all pass.
    answers: Mutex<Receiver<()>>,
}

impl Hive for HeldHive {
    fn capabilities(&self) -> Result<Capabilities, HiveError> {
        let _ = self.asked.lock().unwrap().send(());
        let _ = self.answers.lock().unwrap().recv();
        self.inner.capabilities()
    }
    fn hubs_hives(&self, hub: &str) -> Result<Vec<HiveListing>, HiveError> {
        self.inner.hubs_hives(hub)
    }
    fn check_model(&self, h: &str, t: &str, m: &str, e: &str) -> Result<Admission, HiveError> {
        self.inner.check_model(h, t, m, e)
    }
    fn join(&self, hub: &str, hive: &str) -> Result<HiveRef, HiveError> {
        self.inner.join(hub, hive)
    }
    fn joined_hives(&self) -> Result<Vec<JoinedHive>, HiveError> {
        self.inner.joined_hives()
    }
    fn hive_version(&self, hive: &str) -> Result<Option<String>, HiveError> {
        self.inner.hive_version(hive)
    }
    fn relay_start(
        &self,
        profile: &str,
        reserve: u8,
        role: Option<&str>,
        model: Option<RelayModel<'_>>,
    ) -> Result<(), HiveError> {
        self.inner.relay_start(profile, reserve, role, model)
    }
    fn relay_status(&self, name: &str) -> Result<RelayStatus, HiveError> {
        self.inner.relay_status(name)
    }
    fn relay_pause(&self, name: &str) -> Result<(), HiveError> {
        self.inner.relay_pause(name)
    }
    fn relay_resume(&self, name: &str) -> Result<(), HiveError> {
        self.inner.relay_resume(name)
    }
    fn relay_drain(&self, name: &str) -> Result<(), HiveError> {
        self.inner.relay_drain(name)
    }
    fn relay_hand_back(&self, name: &str) -> Result<(), HiveError> {
        self.inner.relay_hand_back(name)
    }
    fn relay_stop(&self, name: &str) -> Result<(), HiveError> {
        self.inner.relay_stop(name)
    }
    fn hive_add_relay(
        &self,
        h: &str,
        name: &str,
        tool: &str,
        m: RelayModel<'_>,
    ) -> Result<(), HiveError> {
        self.inner.hive_add_relay(h, name, tool, m)
    }
    fn hive_remove_relay(&self, name: &str) -> Result<(), HiveError> {
        self.inner.hive_remove_relay(name)
    }
    fn github_sign_in(&self, token: &str) -> Result<(), HiveError> {
        self.inner.github_sign_in(token)
    }
}

/// A service that has just started and looks for a relay, and cannot get on
/// with that until `answers` lets it.
struct StartingService {
    service: Arc<ForagerService>,
    hive: Arc<HeldHive>,
    asked: Receiver<()>,
    answers: Sender<()>,
    dir: tempfile::TempDir,
}

/// What an earlier service left running for the hive `bees`.
#[derive(Clone, Copy, PartialEq)]
enum Left {
    Nothing,
    RelayWithoutTask,
    RelayWithTask,
}

async fn starting_service(left: Left) -> StartingService {
    let starting = new_service(left).await;
    starting.wait_until_asked().await;
    starting
}

/// The same service before it has done anything at all.
async fn new_service(left: Left) -> StartingService {
    let dir = tempfile::tempdir().unwrap();
    let settings = dir.path().join("settings.json");
    let saved = r#"{"start_at_login":false,"quota_reserve_percent":20,
        "consent":{"statement":NUMBER,"given_at":1798000000}}"#
            .replace("NUMBER", &CONSENT_STATEMENT_NUMBER.to_string());
    std::fs::write(&settings, saved).unwrap();
    let inner = FakeHiveClient::new();
    inner.add_joined_externally("bees", "https://hub.example.com");
    inner.set_active_profile("bees");
    if left != Left::Nothing {
        inner.start_relay_externally("bees");
    }
    if left == Left::RelayWithTask {
        let mut status = inner.get_relay_status();
        status.status = "working".into();
        status.current_task = Some(RelayTask {
            repository: "example/repo".into(),
            issue_or_pr: "#1".into(),
            started_at: "2026-07-24T10:00:00Z".into(),
            hold_deadline: None,
        });
        inner.set_relay_status(status);
    }
    let (ask, asked) = channel();
    let (answers, wait) = channel();
    let hive = Arc::new(HeldHive {
        inner,
        asked: Mutex::new(ask),
        answers: Mutex::new(wait),
    });
    let options = ServiceOptions {
        hive: Some(hive.clone()),
        settings_file: Some(settings),
    };
    let config = SocketConfig::in_dir(dir.path(), AuthToken::new());
    let service = Arc::new(ForagerService::start_with(config, options).await.unwrap());
    let checks = SetupPrerequisites {
        container_runtime: CheckResult::Ok,
        hivectl: CheckResult::Ok,
        github_signin: CheckResult::Ok,
        claude_signin: CheckResult::Ok,
    };
    service.send_command(ServiceCommand::UpdateSetup { checks }).await.unwrap();
    StartingService { service, hive, asked, answers, dir }
}

impl StartingService {
    /// Wait until hivectl was asked for its capabilities once more.
    async fn wait_until_asked(&self) {
        timeout(Duration::from_secs(20), async {
            while self.asked.try_recv().is_err() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("hivectl was never asked");
    }

    /// Send `cmd` and leave it with the service: the answer comes later.
    async fn press(&self, cmd: ServiceCommand) -> Pressed {
        let service = self.service.clone();
        let mut answer: Pressed = Box::pin(async move {
            let answer = service.send_command(cmd).await;
            answer.map_or_else(|e| e.to_string(), |()| String::new())
        });
        tokio::select! {
            biased;
            early = &mut answer => Box::pin(ready(early)),
            () = ready(()) => answer,
        }
    }

    async fn state(&self) -> Value {
        serde_json::to_value(self.service.get_state().await).unwrap()
    }
}

type Pressed = Pin<Box<dyn Future<Output = String> + Send>>;

/// The answer to a command; it has to come.
async fn answer(pressed: Pressed) -> String {
    timeout(Duration::from_secs(20), pressed).await.expect("no answer")
}

fn stop() -> ServiceCommand {
    ServiceCommand::Quit { finish_first: false }
}

fn no_new_tasks(enabled: bool) -> ServiceCommand {
    ServiceCommand::SetNoNewTasks { enabled }
}

fn join(hive: &str) -> ServiceCommand {
    ServiceCommand::JoinHive {
        hub: "https://hub.example.com".into(),
        address: None,
        hive: hive.into(),
    }
}

fn quit_forager(finish_first: bool) -> ServiceCommand {
    ServiceCommand::Exit { finish_first, anyway: false }
}

/// A connection of a window, past its Hello, that the test writes to itself.
async fn window(dir: &Path) -> UnixStream {
    let token = std::fs::read_to_string(dir.join("token")).unwrap();
    let mut stream = UnixStream::connect(dir.join("socket")).await.unwrap();
    let version = forager_core::protocol::PROTOCOL_VERSION;
    let hello = json!({"type": "Hello", "version": version, "token": token.trim()});
    stream.write_all(format!("{hello}\n").as_bytes()).await.unwrap();
    while stream.read_u8().await.unwrap() != b'\n' {}
    stream
}

#[tokio::test]
async fn a_stop_during_startup_stops_the_relay_that_is_found() {
    // Sent before the service has read which hives are joined, and after.
    for at_once in [true, false] {
        let starting = new_service(Left::RelayWithTask).await;
        if !at_once {
            starting.wait_until_asked().await;
        }
        let stopped = starting.press(stop()).await;
        starting.answers.send(()).unwrap();

        assert_eq!(answer(stopped).await, "", "at once: {at_once}");
        let status = starting.hive.inner.get_relay_status().status;
        assert_eq!(status, "stopped", "at once: {at_once}");
        assert_eq!(starting.state().await["mode"], "Idle");
    }
}

#[tokio::test]
async fn commands_during_startup_act_on_the_relay_that_is_found() {
    let named = || "bees-review".to_string();
    let running = "Stop contributing before you change the AI tool (TOOL_WHILE_RUNNING)";
    let working = "Forager is working for bees. Stop it, or let it finish, before choosing wasps. \
        (SWITCH_WHILE_WORKING)";
    let no_relay = "No relay named bees-review is running under Forager (NO_RELAY)";
    let not_saved = "No relay named bees-review is saved for bees (NO_RELAY)";
    let add = ServiceCommand::AddRelay {
        name: named(),
        role: None,
        model: "claude-opus-5-5".into(),
        effort: "high".into(),
        tool: None,
    };
    let cases = [
        (no_new_tasks(true), "", "Draining"),
        (no_new_tasks(false), "", "Working"),
        (ServiceCommand::Pause, "", "Paused"),
        (ServiceCommand::Resume, "", "Working"),
        (ServiceCommand::KeepContributing, "", "Working"),
        (quit_forager(true), "", "Draining"),
        (join("wasps"), working, "Working"),
        (join("bees"), "", "Working"),
        (ServiceCommand::SetTool { hive: None, tool: "agy".into() }, running, "Working"),
        (add, "", "Working"),
        (ServiceCommand::RemoveRelay { name: named() }, not_saved, "Working"),
        (
            ServiceCommand::SetNoNewTasksNamed { name: named(), enabled: true },
            no_relay,
            "Working",
        ),
        (
            ServiceCommand::QuitNamed { name: named(), finish_first: false },
            no_relay,
            "Working",
        ),
    ];
    for (cmd, expected, mode) in cases {
        let what = format!("{cmd:?}");
        let starting = starting_service(Left::RelayWithTask).await;
        let pressed = starting.press(cmd).await;
        starting.answers.send(()).unwrap();
        assert_eq!(answer(pressed).await, expected, "{what}");
        assert_eq!(starting.state().await["mode"], mode, "{what}");
    }
}

#[tokio::test]
async fn joining_another_hive_during_startup_works_without_a_running_task() {
    for left in [Left::Nothing, Left::RelayWithoutTask] {
        let starting = starting_service(left).await;
        let joined = starting.press(join("wasps")).await;
        starting.answers.send(()).unwrap();

        assert_eq!(answer(joined).await, "");
        assert_eq!(starting.state().await["hive"]["hive_name"], "wasps");
        let relay = starting.hive.inner.relay_status("bees").unwrap();
        assert_eq!(relay.status, "stopped");
    }
}

#[tokio::test]
async fn commands_during_startup_keep_their_order() {
    // The last one decides whether the relay takes new tasks.
    for (first, mode) in [(true, "Working"), (false, "Draining")] {
        let starting = starting_service(Left::RelayWithTask).await;
        let one = starting.press(no_new_tasks(first)).await;
        let two = starting.press(no_new_tasks(!first)).await;
        starting.answers.send(()).unwrap();

        // Whoever asks for the answers first changes nothing.
        let (two, one) = tokio::join!(answer(two), answer(one));
        assert_eq!((one.as_str(), two.as_str()), ("", ""));
        assert_eq!(starting.state().await["mode"], mode);
    }

    // A stop that follows a start stops the relay that start brought up.
    let starting = starting_service(Left::Nothing).await;
    let start = starting.press(ServiceCommand::Start).await;
    tokio::task::yield_now().await;
    let stopped = starting.press(stop()).await;
    drop(starting.answers);
    assert_eq!((answer(start).await, answer(stopped).await), (String::new(), String::new()));
    assert_eq!(starting.hive.inner.relay_start_calls(), 1);
    assert_eq!(starting.hive.inner.get_relay_status().status, "stopped");
}

#[tokio::test]
async fn a_long_startup_refuses_a_command_in_time_and_blocks_no_other_window() {
    let starting = starting_service(Left::Nothing).await;
    let waiting = starting.press(stop()).await;
    let joining = starting.press(join("wasps")).await;

    // The startup work still runs, and other windows are answered.
    let reserve = ServiceCommand::UpdateSettings {
        quota_reserve_percent: Some(35),
        start_at_login: None,
        skin: None,
    };
    assert_eq!(answer(starting.press(reserve).await).await, "");
    let other = ServiceClient::connect(starting.dir.path()).await.unwrap();
    assert_eq!(other.state().quota_reserve_percent, Some(35));

    let answers = tokio::join!(answer(waiting), answer(joining));
    assert_eq!(answers, (STARTING_UP.to_string(), STARTING_UP.to_string()));
    assert_eq!(starting.hive.inner.join_calls(), 0);

    // Once it is done, a relay that is really being started says so.
    let start = tokio::spawn(starting.press(ServiceCommand::Start).await);
    starting.answers.send(()).unwrap();
    starting.wait_until_asked().await;
    let refused = starting.press(no_new_tasks(true)).await;
    assert_eq!(answer(refused).await, STARTING_THE_RELAY);
    drop(starting.answers);
    assert_eq!(start.await.unwrap(), "");
}

#[tokio::test]
async fn a_window_that_goes_away_takes_its_waiting_command_with_it() {
    let starting = starting_service(Left::RelayWithTask).await;
    let mut gone = window(starting.dir.path()).await;
    let stop = json!({"type": "Quit", "finish_first": false});
    gone.write_all(format!("{stop}\n").as_bytes()).await.unwrap();
    gone.shutdown().await.unwrap();
    // The service closes its side once it has let go of the window.
    let mut rest = String::new();
    timeout(Duration::from_secs(20), gone.read_to_string(&mut rest))
        .await
        .expect("the service kept the connection")
        .unwrap();
    assert_eq!(rest, "", "the window is gone; nothing answers it");

    let stays = starting.press(no_new_tasks(true)).await;
    starting.answers.send(()).unwrap();
    assert_eq!(answer(stays).await, "");
    assert_eq!(starting.state().await["mode"], "Draining");
    assert_eq!(starting.hive.inner.get_relay_status().status, "draining");
}

#[tokio::test]
async fn quitting_forager_during_startup_is_not_held_up() {
    let starting = starting_service(Left::RelayWithTask).await;
    let joining = starting.press(join("wasps")).await;
    let quit = starting.press(quit_forager(false)).await;

    // All of this while hivectl still does not answer.
    assert_eq!(answer(quit).await, "");
    assert_eq!(answer(joining).await, QUITTING);
    timeout(Duration::from_secs(20), starting.service.stopped())
        .await
        .expect("the service did not end");

    // The relay that is found after all is stopped.
    starting.answers.send(()).unwrap();
    starting.service.shutdown_gracefully().await.unwrap();
    assert_eq!(starting.hive.inner.get_relay_status().status, "stopped");
    assert_eq!(starting.hive.inner.join_calls(), 0);
}

#[tokio::test]
async fn a_relay_found_after_quitting_forager_that_does_not_stop_is_left_to_the_next_service() {
    let starting = starting_service(Left::RelayWithTask).await;
    let fails = HiveError::Other("the relay does not stop".into());
    starting.hive.inner.set_fail("relay_stop", fails.clone());
    starting.hive.inner.set_fail("relay_hand_back", fails);
    let quit = starting.press(quit_forager(false)).await;
    assert_eq!(answer(quit).await, "");

    starting.answers.send(()).unwrap();
    starting.service.shutdown_gracefully().await.unwrap();
    let settings = std::fs::read_to_string(starting.dir.path().join("settings.json")).unwrap();
    let settings: Value = serde_json::from_str(&settings).unwrap();
    assert_eq!(settings["left_running"], json!(["bees"]));
}

#[tokio::test]
async fn a_shutdown_during_startup_gives_up_the_commands_that_wait() {
    let starting = starting_service(Left::RelayWithTask).await;
    let joining = starting.press(join("wasps")).await;
    let service = starting.service.clone();
    let ending = tokio::spawn(async move { service.shutdown_gracefully().await });

    // Answered while hivectl still does not answer.
    assert_eq!(answer(joining).await, QUITTING);
    starting.answers.send(()).unwrap();
    ending.await.unwrap().unwrap();
    assert_eq!(starting.hive.inner.get_relay_status().status, "stopped");
    assert_eq!(starting.hive.inner.join_calls(), 0);
}
