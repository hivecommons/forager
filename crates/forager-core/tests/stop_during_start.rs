//! While one relay starts, the others can still be stopped and held, and what
//! stops every relay ends the start too. A relay that did not stop is not
//! forgotten.

use forager_core::hive::fake::FakeHiveClient;
use forager_core::hive::{
    Admission, Hive, HiveError, HiveListing, JoinedHive, RelayModel, RelayQuota, RelayStatus,
    RelayTask,
};
use forager_core::join::CONSENT_STATEMENT_NUMBER;
use forager_core::protocol::{AuthToken, Command};
use forager_core::service::socket::SocketConfig;
use forager_core::service::{ForagerService, ServiceCommand, ServiceOptions};
use forager_core::state::{Capabilities, HiveRef};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex};
use tokio::task::JoinHandle;
use tokio::time::{Duration, pause, resume, sleep};

const CANCELLED: &str = "The start was cancelled. (START_CANCELLED)";
const WARNING: &str = "RelayStopFailed";
/// What hivectl prints while the container image of a relay is downloaded.
const DOWNLOADING: &str = "Error: start relay: the relay wrote no status within 10s; \
    its supervisor is still starting it; see relay-launch.log\n\
    Pulling ghcr.io/hivecommons/hive-contributor:candidate (podman)...\n";

/// What one relay does.
#[derive(Clone, Default)]
struct One {
    runs: bool,
    drained: bool,
    has_task: bool,
}

#[derive(Default)]
struct Script {
    relays: BTreeMap<String, One>,
    /// What hivectl was asked, such as `start docs`.
    asked: Vec<String>,
    /// What it does not answer yet.
    held: BTreeSet<String>,
    /// What does not work.
    fails: BTreeSet<String>,
    /// The relays whose image is downloaded first: the first answer to `start
    /// docs` says so, and then `start again docs` is asked.
    downloads: BTreeSet<String>,
    /// How much of the usage is left.
    left: u8,
}

/// hivectl with the hive `bees` and its saved relays `docs` and `scan`, each
/// with a state of its own.
struct Hivectl {
    inner: FakeHiveClient,
    script: Mutex<Script>,
    changed: Condvar,
}

impl Hivectl {
    fn new() -> Arc<Self> {
        let inner = FakeHiveClient::new();
        inner.add_joined_externally("bees", "https://hub.example.com");
        inner.set_active_profile("bees");
        let model = RelayModel { model: "claude-opus-5-5", effort: "high" };
        for name in ["docs", "scan"] {
            inner.hive_add_relay("bees", name, "claude", model).unwrap();
        }
        let script = Mutex::new(Script { left: 80, ..Script::default() });
        Arc::new(Hivectl { inner, script, changed: Condvar::new() })
    }

    /// Change what hivectl does from now on.
    fn set(&self, change: impl FnOnce(&mut Script)) {
        change(&mut self.script.lock().unwrap());
        self.changed.notify_all();
    }

    fn hold(&self, what: &str) {
        self.set(|script| _ = script.held.insert(what.into()));
    }

    fn answer(&self, what: &str) {
        self.set(|script| _ = script.held.remove(what));
    }

    fn fail(&self, what: &str) {
        self.set(|script| _ = script.fails.insert(what.into()));
    }

    fn mend(&self, what: &str) {
        self.set(|script| _ = script.fails.remove(what));
    }

    fn give_task(&self, relay: &str) {
        self.set(|script| script.relays.entry(relay.into()).or_default().has_task = true);
    }

    fn one(&self, relay: &str) -> One {
        self.script.lock().unwrap().relays.get(relay).cloned().unwrap_or_default()
    }

    /// The relays that run.
    fn running(&self) -> Vec<String> {
        let script = self.script.lock().unwrap();
        let running = script.relays.iter().filter(|(_, one)| one.runs);
        running.map(|(name, _)| name.clone()).collect()
    }

    /// Whether hivectl was asked for `what`.
    fn was_asked(&self, what: &str) -> bool {
        self.script.lock().unwrap().asked.iter().any(|asked| asked == what)
    }

    async fn wait_until_asked(&self, what: &str) {
        for _ in 0..2000 {
            if self.was_asked(what) {
                return;
            }
            sleep(Duration::from_millis(5)).await;
        }
        panic!("hivectl was not asked for {what}");
    }

    /// Answer `what`, and then have `change` happen to the relay `name`.
    fn run(&self, what: &str, name: &str, change: fn(&mut One)) -> Result<(), HiveError> {
        let what = format!("{what} {name}");
        let mut script = self.script.lock().unwrap();
        script.asked.push(what.clone());
        // A test that fails does not wait for ever.
        let limit = std::time::Duration::from_secs(20);
        let held = |script: &mut Script| script.held.contains(&what);
        let (mut script, _) = self.changed.wait_timeout_while(script, limit, held).unwrap();
        if script.fails.contains(&what) {
            return Err(HiveError::Other(format!("{what}: no answer")));
        }
        change(script.relays.entry(name.to_string()).or_default());
        Ok(())
    }
}

impl Hive for Hivectl {
    fn capabilities(&self) -> Result<Capabilities, HiveError> {
        self.run("capabilities", "", |_| {})?;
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
        _reserve: u8,
        _role: Option<&str>,
        _model: Option<RelayModel<'_>>,
    ) -> Result<(), HiveError> {
        let downloads = self.script.lock().unwrap().downloads.contains(profile);
        if downloads && !self.was_asked(&format!("start {profile}")) {
            self.run("start", profile, |_| {})?;
            return Err(HiveError::HivectlFailed {
                command: "hivectl relay start".into(),
                code: 1,
                stderr: DOWNLOADING.into(),
            });
        }
        self.run(if downloads { "start again" } else { "start" }, profile, |one| {
            *one = One { runs: true, has_task: one.has_task, ..One::default() };
        })
    }
    fn relay_status(&self, name: &str) -> Result<RelayStatus, HiveError> {
        self.run("status", name, |_| {})?;
        let one = self.one(name);
        let (status, why) = match (one.runs, one.has_task, one.drained) {
            (false, ..) => ("stopped", None),
            (_, true, false) => ("working", None),
            (_, true, true) => ("draining", Some("drain_requested")),
            (_, false, false) => ("idle", Some("no_work")),
            (_, false, true) => ("idle", Some("drained")),
        };
        let task = RelayTask {
            repository: "example/repo".into(),
            issue_or_pr: "#1".into(),
            started_at: "2026-12-24T10:00:00Z".into(),
            hold_deadline: None,
        };
        let quota = RelayQuota {
            source: "automatic".into(),
            left_percent: Some(self.script.lock().unwrap().left),
            ..RelayQuota::default()
        };
        Ok(RelayStatus {
            hive: "bees".into(),
            status: status.into(),
            readiness: HashMap::new(),
            idle_reason: why.map(str::to_string),
            login: None,
            current_task: Some(task).filter(|_| one.runs && one.has_task),
            isolation: Some("podman".to_string()).filter(|_| one.runs),
            version: Some("6.450.0".into()),
            quota: Some(quota).filter(|_| one.runs),
            tasks: None,
            beside: Vec::new(),
            intake_stopped: false,
        })
    }
    fn relay_pause(&self, name: &str) -> Result<(), HiveError> {
        self.run("pause", name, |_| {})
    }
    fn relay_resume(&self, name: &str) -> Result<(), HiveError> {
        self.run("resume", name, |one| one.drained = false)
    }
    fn relay_drain(&self, name: &str) -> Result<(), HiveError> {
        self.run("drain", name, |one| one.drained = true)
    }
    fn relay_hand_back(&self, name: &str) -> Result<(), HiveError> {
        self.run("hand-back", name, |one| one.has_task = false)
    }
    fn relay_stop(&self, name: &str) -> Result<(), HiveError> {
        self.run("stop", name, |one| *one = One::default())
    }
    fn github_sign_in(&self, token: &str) -> Result<(), HiveError> {
        self.inner.github_sign_in(token)
    }
}

/// A service with its settings in `dir` and `more` in them. It may still look
/// for relays that run.
async fn new_service(hive: &Arc<Hivectl>, dir: &Path, more: Value) -> Arc<ForagerService> {
    let mut saved = json!({
        "start_at_login": false, "quota_reserve_percent": 20,
        "consent": {"statement": CONSENT_STATEMENT_NUMBER, "given_at": 1_798_000_000},
    });
    saved.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    let settings = dir.join("settings.json");
    std::fs::write(&settings, saved.to_string()).unwrap();
    let options = ServiceOptions { hive: Some(hive.clone()), settings_file: Some(settings) };
    let config = SocketConfig::in_dir(dir, AuthToken::new());
    Arc::new(ForagerService::start_with(config, options).await.unwrap())
}

/// A service that is ready to start relays.
async fn service(hive: &Arc<Hivectl>, dir: &Path, more: Value) -> Arc<ForagerService> {
    let service = new_service(hive, dir, more).await;
    let checks = json!({
        "container_runtime": "Ok", "hivectl": "Ok", "github_signin": "Ok", "claude_signin": "Ok",
    });
    send(&service, json!({"type": "UpdateSetup", "checks": checks})).await;
    // A command for a relay waits until the search at the start is over.
    send(&service, json!({"type": "AllowNewTasks"})).await;
    service
}

/// The answer to `command`, as the window writes it: `""`, or the error.
async fn send(service: &ForagerService, command: Value) -> String {
    let command: Command = serde_json::from_value(command).unwrap();
    let answer = service.send_command(ServiceCommand::from(command)).await;
    answer.map_or_else(|e| e.to_string(), |()| String::new())
}

/// `kind` for the relay `relay`. The hive's own is not named.
fn command(kind: &str, relay: &str) -> Value {
    match relay {
        "bees" => json!({"type": kind}),
        _ => json!({"type": kind, "relay": relay}),
    }
}

/// Stop the relay `relay` only, or every relay.
fn stop(relay: Option<&str>) -> Value {
    json!({"type": "Quit", "finish_first": false, "relay": relay})
}

/// Send `command` without waiting for its answer.
fn later(service: &Arc<ForagerService>, command: Value) -> JoinHandle<String> {
    let service = service.clone();
    tokio::spawn(async move { send(&service, command).await })
}

/// Start `relay`, which hivectl does not get done until `start <relay>` is
/// answered.
async fn starting(
    hive: &Hivectl,
    service: &Arc<ForagerService>,
    relay: &str,
) -> JoinHandle<String> {
    hive.hold(&format!("start {relay}"));
    let start = later(service, command("Start", relay));
    hive.wait_until_asked(&format!("start {relay}")).await;
    start
}

/// Start `relay`, whose image is downloaded until `start again <relay>` is
/// answered.
async fn downloading(
    hive: &Hivectl,
    service: &Arc<ForagerService>,
    relay: &str,
) -> JoinHandle<String> {
    hive.set(|script| _ = script.downloads.insert(relay.into()));
    hive.hold(&format!("start again {relay}"));
    let start = later(service, command("Start", relay));
    wait_until_shown(service).await;
    start
}

/// Wait until the state says that a start takes long.
async fn wait_until_shown(service: &ForagerService) {
    for _ in 0..2000 {
        if !state(service).await["starting"].is_null() {
            return;
        }
        sleep(Duration::from_millis(5)).await;
    }
    panic!("the start is not shown");
}

/// The answer to `command`, which is sent while hivectl does not answer `what`
/// yet.
async fn send_while_held(
    hive: &Hivectl,
    service: &Arc<ForagerService>,
    command: Value,
    what: &str,
) -> String {
    let answer = later(service, command);
    // The service has it when hivectl answers.
    sleep(Duration::from_millis(200)).await;
    hive.answer(what);
    answer.await.unwrap()
}

async fn state(service: &ForagerService) -> Value {
    serde_json::to_value(service.get_state().await).unwrap()
}

/// The reason that the row of `relay` shows, or `no row`.
async fn reason(service: &ForagerService, relay: &str) -> String {
    let state = state(service).await;
    let rows = state["relays"].as_array().cloned().unwrap_or_default();
    let row = rows.iter().find(|row| row["name"] == relay);
    row.map_or("no row".into(), |row| row["reason"].to_string())
}

fn saved(dir: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(dir.join("settings.json")).unwrap()).unwrap()
}

#[tokio::test]
async fn a_start_leaves_the_buttons_of_the_other_relays_alone() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Hivectl::new();
    let service = service(&hive, dir.path(), json!({})).await;
    for relay in ["bees", "docs"] {
        assert_eq!(send(&service, command("Start", relay)).await, "");
    }
    let start = starting(&hive, &service, "scan").await;
    for relay in ["docs", "bees"] {
        assert_eq!(send(&service, command("NoNewTasks", relay)).await, "", "{relay}");
        assert!(hive.one(relay).drained, "{relay} takes new tasks");
        assert_eq!(send(&service, command("AllowNewTasks", relay)).await, "", "{relay}");
        assert!(!hive.one(relay).drained, "{relay} takes no tasks");
        assert_eq!(send(&service, stop(Some(relay))).await, "", "{relay}");
        assert!(!hive.one(relay).runs, "{relay} runs");
    }
    hive.answer("start scan");
    assert_eq!(start.await.unwrap(), "");
    assert_eq!(hive.running(), ["scan"]);
}

#[tokio::test]
async fn a_stop_of_every_relay_ends_a_start_that_has_just_begun() {
    let quit = json!({"type": "Exit", "finish_first": false, "anyway": false});
    for all in [stop(None), quit] {
        let dir = tempfile::tempdir().unwrap();
        let hive = Hivectl::new();
        let service = service(&hive, dir.path(), json!({})).await;
        assert_eq!(send(&service, command("Start", "bees")).await, "");
        let start = starting(&hive, &service, "docs").await;
        let answer = send_while_held(&hive, &service, all.clone(), "start docs").await;
        assert_eq!(answer, "", "{all}");
        assert_eq!(start.await.unwrap(), CANCELLED);
        assert_eq!(hive.running(), Vec::<String>::new(), "{all}");
    }
}

#[tokio::test]
async fn a_relay_that_is_stopped_gets_no_more_copies() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Hivectl::new();
    let copies = json!({"relay_copies": {"docs": 3}});
    let service = service(&hive, dir.path(), copies).await;
    hive.hold("start docs.2");
    assert_eq!(send(&service, command("Start", "docs")).await, "");
    hive.wait_until_asked("start docs.2").await;
    let answer = send_while_held(&hive, &service, stop(Some("docs")), "start docs.2").await;
    assert_eq!(answer, "");
    // This start waits for its turn after any other.
    assert_eq!(send(&service, command("Start", "scan")).await, "");
    assert_eq!(hive.running(), ["scan"]);
    assert!(!hive.was_asked("start docs.3"));
}

#[tokio::test]
async fn a_relay_that_did_not_stop_is_shown_and_can_be_stopped() {
    for relay in ["bees", "docs"] {
        let dir = tempfile::tempdir().unwrap();
        let hive = Hivectl::new();
        let service = service(&hive, dir.path(), json!({})).await;
        hive.fail(&format!("stop {relay}"));
        let start = downloading(&hive, &service, relay).await;
        let what = format!("start again {relay}");
        let answer = send_while_held(&hive, &service, stop(Some(relay)), &what).await;
        assert!(answer.contains("(RELAY_STOP_FAILED)"), "{answer}");
        assert_ne!(start.await.unwrap(), "");
        assert!(reason(&service, relay).await.contains(WARNING), "{relay}");

        // The next check keeps the warning.
        pause();
        sleep(Duration::from_secs(20)).await;
        resume();
        assert!(reason(&service, relay).await.contains(WARNING), "{relay}");
        assert_eq!(saved(dir.path())["left_running"], json!([relay]));

        hive.mend(&format!("stop {relay}"));
        assert_eq!(send(&service, stop(Some(relay))).await, "");
        assert_eq!(hive.running(), Vec::<String>::new());
        let left = saved(dir.path())["left_running"].clone();
        assert!(left.is_null() || left == json!([]), "{left}");
    }
}

/// The first look at a relay fails, and so does the stop that follows.
#[tokio::test]
async fn a_relay_that_failed_its_first_check_and_did_not_stop_is_not_forgotten() {
    for (relay, cancelled) in [("bees", false), ("docs", false), ("bees", true), ("docs", true)] {
        let dir = tempfile::tempdir().unwrap();
        let hive = Hivectl::new();
        let service = service(&hive, dir.path(), json!({})).await;
        let status = format!("status {relay}");
        let start = starting(&hive, &service, relay).await;
        hive.fail(&format!("stop {relay}"));
        hive.fail(&status);
        hive.hold(&status);
        hive.set(|script| script.asked.clear());
        hive.answer(&format!("start {relay}"));
        hive.wait_until_asked(&status).await;
        let what = format!("{relay}, cancelled: {cancelled}");
        if cancelled {
            let answer = send_while_held(&hive, &service, stop(Some(relay)), &status).await;
            assert!(answer.contains("(RELAY_STOP_FAILED)"), "{what}: {answer:?}");
        }
        hive.answer(&status);
        assert_ne!(start.await.unwrap(), "", "{what}");
        assert!(reason(&service, relay).await.contains(WARNING), "{what}");
        assert_eq!(saved(dir.path())["left_running"], json!([relay]), "{what}");
    }
}

#[tokio::test]
async fn a_stop_of_every_relay_goes_on_when_one_does_not_stop() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Hivectl::new();
    let service = service(&hive, dir.path(), json!({})).await;
    assert_eq!(send(&service, command("Start", "bees")).await, "");
    hive.fail("stop docs");
    let _start = downloading(&hive, &service, "docs").await;
    let answer = send_while_held(&hive, &service, stop(None), "start again docs").await;
    assert!(answer.contains("(RELAY_STOP_FAILED)"), "{answer}");
    assert_eq!(hive.running(), ["docs"]);
    assert!(reason(&service, "docs").await.contains(WARNING));
}

#[tokio::test]
async fn a_logout_while_a_relay_starts_stops_every_relay() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Hivectl::new();
    let service = service(&hive, dir.path(), json!({})).await;
    assert_eq!(send(&service, command("Start", "bees")).await, "");
    let _start = starting(&hive, &service, "docs").await;
    let ends = service.clone();
    let end = tokio::spawn(async move { ends.shutdown_gracefully().await });
    sleep(Duration::from_millis(200)).await;
    hive.answer("start docs");
    end.await.unwrap().unwrap();
    assert_eq!(hive.running(), Vec::<String>::new());
    // "Resume lending" is offered after the next login.
    assert_eq!(saved(dir.path())["lending_for"], "bees");
}

#[tokio::test]
async fn a_logout_while_the_service_looks_for_relays_stops_every_one_it_finds() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Hivectl::new();
    hive.set(|script| {
        for relay in ["bees", "docs"] {
            script.relays.insert(relay.into(), One { runs: true, ..One::default() });
        }
    });
    hive.hold("capabilities ");
    let ran = json!({"lending_for": "bees", "named_running": {"docs": "claude"}});
    let service = new_service(&hive, dir.path(), ran).await;
    hive.wait_until_asked("capabilities ").await;
    let end = tokio::spawn(async move { service.shutdown_gracefully().await });
    sleep(Duration::from_millis(200)).await;
    hive.answer("capabilities ");
    end.await.unwrap().unwrap();
    assert_eq!(hive.running(), Vec::<String>::new());
}

#[tokio::test]
async fn a_start_that_waits_for_another_does_not_come_after_a_stop() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Hivectl::new();
    let service = service(&hive, dir.path(), json!({})).await;
    hive.set(|script| _ = script.downloads.insert("bees".into()));
    hive.hold("start again bees");
    let first = starting(&hive, &service, "bees").await;
    let waits = later(&service, command("Start", "docs"));
    sleep(Duration::from_millis(200)).await;
    // From now on a start is refused, and no longer waits.
    hive.answer("start bees");
    wait_until_shown(&service).await;
    let answer = send_while_held(&hive, &service, stop(None), "start again bees").await;
    assert_eq!(first.await.unwrap(), CANCELLED);
    assert_eq!(waits.await.unwrap(), CANCELLED);
    assert_eq!(answer, "");
    assert_eq!(hive.running(), Vec::<String>::new());
    // One that comes after the stop is started.
    assert_eq!(send(&service, command("Start", "docs")).await, "");
    assert_eq!(hive.running(), ["docs"]);
}

/// `hivectl relay resume` in a terminal ends "No new tasks" too, which the page
/// still shows.
#[tokio::test(start_paused = true)]
async fn no_new_tasks_is_kept_after_a_resume_in_a_terminal() {
    for (relay, has_task) in [("bees", false), ("bees", true), ("docs", false), ("docs", true)] {
        let dir = tempfile::tempdir().unwrap();
        let hive = Hivectl::new();
        let service = service(&hive, dir.path(), json!({})).await;
        if has_task {
            hive.give_task(relay);
        }
        assert_eq!(send(&service, command("Start", relay)).await, "");
        assert_eq!(send(&service, command("NoNewTasks", relay)).await, "");
        sleep(Duration::from_secs(20)).await;
        hive.relay_resume(relay).unwrap();
        sleep(Duration::from_secs(20)).await;
        let what = format!("{relay}, task: {has_task}");
        assert!(hive.one(relay).drained, "{what}: it takes new tasks");

        assert_eq!(send(&service, command("AllowNewTasks", relay)).await, "");
        sleep(Duration::from_secs(20)).await;
        assert!(!hive.one(relay).drained, "{what}: it takes no tasks");
    }
}

/// So does Forager's own hold for the reserve.
#[tokio::test(start_paused = true)]
async fn the_reserve_is_kept_after_a_resume_in_a_terminal() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Hivectl::new();
    let service = service(&hive, dir.path(), json!({})).await;
    assert_eq!(send(&service, command("Start", "docs")).await, "");
    hive.set(|script| script.left = 10);
    sleep(Duration::from_secs(20)).await;
    assert!(hive.one("docs").drained);
    hive.relay_resume("docs").unwrap();
    sleep(Duration::from_secs(20)).await;
    assert!(hive.one("docs").drained, "it takes tasks below the reserve");
    hive.set(|script| script.left = 80);
    sleep(Duration::from_secs(20)).await;
    assert!(!hive.one("docs").drained, "it takes no tasks");
}
