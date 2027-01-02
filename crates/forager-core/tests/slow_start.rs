//! A relay start that takes long: hivectl answers that the relay is still
//! being started, because its container image is downloaded first.

mod captured_log;

use forager_core::hive::fake::FakeHiveClient;
use forager_core::hive::hivectl::HivectlClient;
use forager_core::hive::{
    Admission, Hive, HiveError, HiveListing, JoinedHive, RelayModel, RelayStatus,
};
use forager_core::join::CONSENT_STATEMENT_NUMBER;
use forager_core::protocol::AuthToken;
use forager_core::service::socket::SocketConfig;
use forager_core::service::{ForagerService, ServiceCommand, ServiceOptions};
use forager_core::state::{Capabilities, CheckResult, HiveRef, ImagePull, SetupPrerequisites};
use serde_json::{Value, json};
use std::future::{Future, ready};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::pin::Pin;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use tokio::time::{Duration, timeout};

/// What hivectl prints when its `--wait` runs out, with the end of the
/// relay's launch log below it.
const DOWNLOADING: &str = "Error: start relay bees: the relay wrote no status within 10s; \
    its supervisor is still starting it; see /home/me/.config/hive/instances/bees/relay-launch.log\n\
    Relay launcher: hivectl\n\
    Pulling ghcr.io/hivecommons/hive-contributor:candidate (podman)...\n";
const STARTING: &str = "Error: start relay bees: the relay wrote no status within 10s; \
    its supervisor is still starting it; see /home/me/.config/hive/instances/bees/relay-launch.log\n\
    Pulling ghcr.io/hivecommons/hive-contributor:candidate (podman)...\n\
    Waiting for the relay's first status...\n";

/// A hive whose `hivectl relay start` gives the answers the test sends it:
/// what it prints when it fails, or `None` once the relay runs.
struct SlowHive {
    inner: FakeHiveClient,
    answers: Mutex<Receiver<Option<&'static str>>>,
    /// The relays that were stopped.
    stopped: Mutex<Vec<String>>,
    /// Whether hivectl cannot stop a relay.
    stop_fails: bool,
    /// How much of the image hivectl says is downloaded.
    pull: Mutex<Option<ImagePull>>,
}

impl Hive for SlowHive {
    fn relay_start(
        &self,
        profile: &str,
        reserve: u8,
        role: Option<&str>,
        model: Option<RelayModel<'_>>,
    ) -> Result<(), HiveError> {
        let answer = self.answers.lock().unwrap().recv();
        match answer.expect("hivectl relay start was asked more often than expected") {
            None => self.inner.relay_start(profile, reserve, role, model),
            Some(printed) => Err(HiveError::HivectlFailed {
                command: "hivectl relay start bees".into(),
                code: 1,
                stderr: printed.into(),
            }),
        }
    }
    fn image_pull(&self, name: &str) -> Option<ImagePull> {
        assert_eq!(name, "bees");
        *self.pull.lock().unwrap()
    }
    fn relay_stop(&self, name: &str) -> Result<(), HiveError> {
        self.stopped.lock().unwrap().push(name.to_string());
        if self.stop_fails {
            return Err(HiveError::Other("the relay does not stop".into()));
        }
        self.inner.relay_stop(name)
    }
    fn capabilities(&self) -> Result<Capabilities, HiveError> {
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
    fn github_sign_in(&self, token: &str) -> Result<(), HiveError> {
        self.inner.github_sign_in(token)
    }
}

/// A service in `dir` that is ready to start the relay of the hive `bees`.
async fn ready_service(
    dir: &Path,
    stop_fails: bool,
) -> (Arc<ForagerService>, Arc<SlowHive>, Sender<Option<&'static str>>) {
    let settings = dir.join("settings.json");
    let saved = r#"{"start_at_login":false,"quota_reserve_percent":20,
        "consent":{"statement":NUMBER,"given_at":1798000000}}"#
            .replace("NUMBER", &CONSENT_STATEMENT_NUMBER.to_string());
    std::fs::write(&settings, saved).unwrap();
    let inner = FakeHiveClient::new();
    inner.add_joined_externally("bees", "https://hub.example.com");
    inner.set_active_profile("bees");
    let (send, answers) = channel();
    let hive = Arc::new(SlowHive {
        inner,
        answers: Mutex::new(answers),
        stopped: Mutex::default(),
        stop_fails,
        pull: Mutex::default(),
    });
    let options = ServiceOptions {
        hive: Some(hive.clone()),
        settings_file: Some(settings),
    };
    let service = ForagerService::start_with(SocketConfig::in_dir(dir, AuthToken::new()), options)
        .await
        .unwrap();
    let checks = SetupPrerequisites {
        container_runtime: CheckResult::Ok,
        hivectl: CheckResult::Ok,
        github_signin: CheckResult::Ok,
        claude_signin: CheckResult::Ok,
    };
    service.send_command(ServiceCommand::UpdateSetup { checks }).await.unwrap();
    let service = Arc::new(service);
    wait_until(&service, |state| state["hive"] != Value::Null).await;
    (service, hive, send)
}

/// Wait until the state the windows get is one that `reached` accepts.
async fn wait_until(service: &ForagerService, reached: impl Fn(&Value) -> bool) -> Value {
    let mut events = service.subscribe();
    timeout(Duration::from_secs(20), async {
        loop {
            let state = serde_json::to_value(service.get_state().await).unwrap();
            if reached(&state) {
                return state;
            }
            let _ = events.recv().await;
        }
    })
    .await
    .expect("the state never came")
}

/// The answer to `cmd`: `""`, or the error.
fn send(
    service: &Arc<ForagerService>,
    cmd: ServiceCommand,
) -> Pin<Box<dyn Future<Output = String> + Send>> {
    let service = service.clone();
    Box::pin(async move {
        let answer = service.send_command(cmd).await;
        answer.map_or_else(|e| e.to_string(), |()| String::new())
    })
}

/// Start the relay and have hivectl answer once that its image downloads.
async fn downloading_start(
    service: &Arc<ForagerService>,
    answers: &Sender<Option<&'static str>>,
) -> tokio::task::JoinHandle<String> {
    let mut start = tokio::spawn(send(service, ServiceCommand::Start));
    answers.send(Some(DOWNLOADING)).unwrap();
    tokio::select! {
        ended = &mut start => panic!("the start ended during the download: {}", ended.unwrap()),
        // The state says the start is under way from the moment it was asked
        // for; the download is what this waits for.
        state = wait_until(service, |state| state["starting"]["downloading"] == json!(true)) => {
            assert_eq!(state["starting"]["relay"], "bees");
        }
    }
    start
}

/// Send `cmd` while hivectl waits for the relay, and only then let hivectl
/// answer.
async fn send_during_the_download(
    service: &Arc<ForagerService>,
    answers: &Sender<Option<&'static str>>,
    cmd: ServiceCommand,
) -> String {
    let mut answer = send(service, cmd);
    tokio::select! {
        biased;
        early = &mut answer => panic!("answered before the relay was stopped: {early:?}"),
        () = ready(()) => {}
    }
    answers.send(Some(DOWNLOADING)).unwrap();
    timeout(Duration::from_secs(20), answer).await.expect("no answer")
}

#[tokio::test]
async fn a_start_waits_for_a_long_download_and_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let (service, hive, answers) = ready_service(dir.path(), false).await;
    let start = downloading_start(&service, &answers).await;

    let second = send(&service, ServiceCommand::Start).await;
    assert!(second.contains("(START_IN_PROGRESS)"), "{second}");

    // Half an hour of it, and then the relay's own start.
    for _ in 0..180 {
        answers.send(Some(DOWNLOADING)).unwrap();
    }
    answers.send(Some(STARTING)).unwrap();
    wait_until(&service, |state| state["starting"]["downloading"] == json!(false)).await;
    answers.send(None).unwrap();

    assert_eq!(start.await.unwrap(), "");
    let state = serde_json::to_value(service.get_state().await).unwrap();
    assert_ne!(state["relay"], Value::Null);
    assert_eq!(state["starting"], Value::Null);
    assert!(hive.stopped.lock().unwrap().is_empty());
}

#[tokio::test]
async fn the_state_has_how_much_of_the_image_is_downloaded() {
    let dir = tempfile::tempdir().unwrap();
    let (service, hive, answers) = ready_service(dir.path(), false).await;
    let start = downloading_start(&service, &answers).await;
    let state = serde_json::to_value(service.get_state().await).unwrap();
    assert_eq!(state["starting"]["pull"], Value::Null);

    for done in [246_217_356, 2_128_429_167] {
        let total = 2_128_429_167;
        *hive.pull.lock().unwrap() = Some(ImagePull { done, total });
        answers.send(Some(DOWNLOADING)).unwrap();
        let pull = json!({ "done": done, "total": total });
        wait_until(&service, |state| state["starting"]["pull"] == pull).await;
    }

    // The relay's own start is no download.
    answers.send(Some(STARTING)).unwrap();
    let state = wait_until(&service, |state| state["starting"]["downloading"] == json!(false)).await;
    assert_eq!(state["starting"]["pull"], Value::Null);
    answers.send(None).unwrap();
    assert_eq!(start.await.unwrap(), "");
}

#[test]
fn hivectl_says_how_much_of_the_image_is_downloaded() {
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("hivectl");
    // Answers `relay status <name> -o json` with the file of that name.
    let script = "#!/bin/sh\n[ \"$1 $2 $4 $5\" = 'relay status -o json' ] && cat \"$(dirname \"$0\")/$3\"\n";
    std::fs::write(&program, script).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let client = HivectlClient::lazy(Some(program.display().to_string()));
    let pull = |rest: &str| {
        let status = format!(r#"{{"schema":"hive.relay.status/v1","state":"stopped"{rest}}}"#);
        std::fs::write(dir.path().join("bees"), status).unwrap();
        client.image_pull("bees")
    };
    let progress = |done: u64, total: u64| {
        pull(&format!(
            r#","image_pull":{{"image":"ghcr.io/hivecommons/hive-contributor:candidate","started_at":"2026-12-25T02:14:57Z","progress":{{"layers_total":52,"layers_done":6,"bytes_total":{total},"bytes_done":{done}}}}}"#
        ))
    };

    // Another test that forks while the script is open for writing makes the
    // first run fail with "text file busy".
    for _ in 0..20 {
        if progress(1, 2).is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let (done, total) = (246_217_356, 2_128_429_167);
    assert_eq!(progress(done, total), Some(ImagePull { done, total }));
    // Never more than all of it, and nothing to divide by zero.
    assert_eq!(progress(9, 4), Some(ImagePull { done: 4, total: 4 }));
    assert_eq!(progress(0, 0), None);
    // An older hivectl, and one that does not know the size yet.
    assert_eq!(pull(""), None);
    assert_eq!(pull(r#","image_pull":{"image":"x","started_at":"2026-12-25T02:14:57Z"}"#), None);
}

#[tokio::test]
async fn stop_contributing_cancels_a_download() {
    let dir = tempfile::tempdir().unwrap();
    let (service, hive, answers) = ready_service(dir.path(), false).await;
    let start = downloading_start(&service, &answers).await;

    let quit = ServiceCommand::Quit { finish_first: false };
    assert_eq!(send_during_the_download(&service, &answers, quit).await, "");
    assert_eq!(start.await.unwrap(), "The start was cancelled. (START_CANCELLED)");
    assert_eq!(*hive.stopped.lock().unwrap(), ["bees"]);
    let state = serde_json::to_value(service.get_state().await).unwrap();
    assert_eq!(state["mode"], "Idle");
    assert_eq!(state["starting"], Value::Null);
}

#[tokio::test]
async fn cancelling_one_relays_download_keeps_the_service() {
    let dir = tempfile::tempdir().unwrap();
    let (service, hive, answers) = ready_service(dir.path(), false).await;
    let start = downloading_start(&service, &answers).await;

    let cancel = ServiceCommand::QuitNamed { name: "bees".into(), finish_first: false };
    assert_eq!(send_during_the_download(&service, &answers, cancel).await, "");
    assert_eq!(start.await.unwrap(), "The start was cancelled. (START_CANCELLED)");
    assert_eq!(*hive.stopped.lock().unwrap(), ["bees"]);

    // The relay can be started again.
    answers.send(None).unwrap();
    assert_eq!(send(&service, ServiceCommand::Start).await, "");
    assert!(service.get_state().await.relay.is_some());
}

#[tokio::test]
async fn quitting_forager_during_a_download_stops_the_relay_and_ends_the_service() {
    let dir = tempfile::tempdir().unwrap();
    let (service, hive, answers) = ready_service(dir.path(), false).await;
    let _start = downloading_start(&service, &answers).await;

    let exit = ServiceCommand::Exit { finish_first: false, anyway: false };
    assert_eq!(send_during_the_download(&service, &answers, exit).await, "");
    assert_eq!(*hive.stopped.lock().unwrap(), ["bees"]);
    timeout(Duration::from_secs(20), service.stopped())
        .await
        .expect("the service went on after Forager was quit");
}

#[tokio::test]
async fn a_cancelled_start_whose_relay_does_not_stop_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let (service, _hive, answers) = ready_service(dir.path(), true).await;
    let start = downloading_start(&service, &answers).await;

    let quit = ServiceCommand::Quit { finish_first: false };
    let answer = send_during_the_download(&service, &answers, quit).await;
    assert!(answer.contains("(RELAY_STOP_FAILED)"), "{answer}");
    assert_ne!(start.await.unwrap(), "");
    let settings = std::fs::read_to_string(dir.path().join("settings.json")).unwrap();
    let settings: Value = serde_json::from_str(&settings).unwrap();
    assert_eq!(settings["left_running"], json!(["bees"]));
}

#[tokio::test]
async fn a_start_that_hangs_without_a_download_still_fails() {
    let dir = tempfile::tempdir().unwrap();
    let (service, hive, answers) = ready_service(dir.path(), false).await;
    for _ in 0..10 {
        answers.send(Some(STARTING)).unwrap();
    }
    let answer = send(&service, ServiceCommand::Start).await;
    assert!(answer.contains("(RELAY_START_FAILED)"), "{answer}");
    let state = serde_json::to_value(service.get_state().await).unwrap();
    let reason = state["reason"].to_string();
    assert!(reason.contains("did not start within 100 seconds"), "{reason}");
    assert_eq!(*hive.stopped.lock().unwrap(), ["bees"]);
}

#[tokio::test]
async fn a_cancelled_start_is_logged_as_a_stop_that_is_done() {
    captured_log::start();
    let dir = tempfile::tempdir().unwrap();
    let (service, _hive, answers) = ready_service(dir.path(), false).await;
    let start = downloading_start(&service, &answers).await;

    send(&service, ServiceCommand::Start).await;
    let quit = ServiceCommand::Quit { finish_first: false };
    assert_eq!(send_during_the_download(&service, &answers, quit).await, "");
    start.await.unwrap();
    assert_eq!(
        captured_log::take(&["relay start", "relay stop"]),
        [
            "INFO relay start: asked for",
            "INFO relay start: refused, START_IN_PROGRESS",
            "INFO relay stop: asked for, its start is cancelled",
            "INFO relay stop: done",
        ]
    );
}

#[tokio::test]
async fn a_relay_left_running_by_a_quit_is_logged_when_the_next_service_stops_it() {
    captured_log::start();
    let dir = tempfile::tempdir().unwrap();
    let settings = dir.path().join("settings.json");
    let saved = r#"{"start_at_login":false,"quota_reserve_percent":20,"left_running":["bees","scout"]}"#;
    std::fs::write(&settings, saved).unwrap();
    let hive = FakeHiveClient::new();
    hive.add_joined_externally("bees", "https://hub.example.com");
    hive.set_active_profile("bees");
    hive.start_relay_externally("bees");
    hive.start_relay_externally("scout");
    let options = ServiceOptions { hive: Some(Arc::new(hive)), settings_file: Some(settings) };
    let config = SocketConfig::in_dir(dir.path(), AuthToken::new());
    let service = ForagerService::start_with(config, options).await.unwrap();
    service.shutdown().await.unwrap();
    assert_eq!(
        captured_log::take(&["relay start", "relay stop"]),
        [
            "INFO relay stop: done by Forager, it was left running when Forager was quit",
            "INFO relay stop of scout: done by Forager, it was left running when Forager was quit",
        ]
    );
}
