//! While one relay starts, the others can still be stopped and held, and what
//! stops every relay ends the start too. A relay that did not stop is not
//! forgotten.

mod captured_log;

use forager_core::hive::fake::FakeHiveClient;
use forager_core::hive::{
    Admission, Hive, HiveError, HiveListing, JoinedHive, RelayModel, RelayQuota, RelayStatus,
    RelayTask,
};
use forager_core::join::CONSENT_STATEMENT_NUMBER;
use forager_core::protocol::{AuthToken, Command};
use forager_core::service::client::ServiceClient;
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
    /// The relays that hivectl still brings up, although nobody waits for them.
    coming: BTreeSet<String>,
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
            (false, ..) if self.script.lock().unwrap().coming.contains(name) => {
                ("stopped", Some("still_starting"))
            }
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
    fn free_memory_gb(&self) -> Option<u64> {
        self.run("memory", "", |_| {}).ok()?;
        self.inner.free_memory_gb()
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

/// Wait until the state says that a start takes long: hivectl has answered
/// once that the relay is still being started, so its image is downloaded.
/// The state says a start is under way from the moment it was asked for, so
/// that alone no longer means the download has begun.
async fn wait_until_shown(service: &ForagerService) {
    for _ in 0..2000 {
        if state(service).await["starting"]["downloading"] == json!(true) {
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
async fn a_stop_can_be_taken_back_while_another_relay_starts() {
    for (kept, starts) in [("bees", "docs"), ("docs", "bees")] {
        let dir = tempfile::tempdir().unwrap();
        let hive = Hivectl::new();
        let service = service(&hive, dir.path(), json!({})).await;
        hive.give_task(kept);
        assert_eq!(send(&service, command("Start", kept)).await, "");
        let finish = json!({"type": "Quit", "finish_first": true, "relay": kept});
        assert_eq!(send(&service, finish).await, "");
        let start = starting(&hive, &service, starts).await;
        assert_eq!(send(&service, json!({"type": "KeepContributing"})).await, "", "{kept}");
        assert!(hive.was_asked(&format!("resume {kept}")), "{kept}");
        hive.answer(&format!("start {starts}"));
        assert_eq!(start.await.unwrap(), "", "{kept}");
        let now = state(&service).await;
        assert_eq!(now["after_task"], Value::Null, "{kept}");
        for row in now["relays"].as_array().unwrap() {
            assert_eq!(row["after_task"], Value::Null, "{kept}: {row}");
        }
        assert_eq!(hive.running(), ["bees", "docs"]);
    }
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

/// The first seconds of a start, while hivectl has not answered yet — for
/// about ten seconds, the time its `--wait` gives the relay: the state names
/// the relay the start is for, so a window that stops another relay names
/// its own, as its dialog does, and leaves the start alone. Stop all still
/// ends such a start, as the test above says.
#[tokio::test]
async fn the_first_seconds_of_a_start_name_the_relay_and_keep_it_from_a_stop() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Hivectl::new();
    let service = service(&hive, dir.path(), json!({})).await;
    assert_eq!(send(&service, command("Start", "bees")).await, "");
    let start = starting(&hive, &service, "docs").await;
    // hivectl has not answered "start docs" yet, so no slow start has been
    // shown; the state says the start is under way all the same.
    let now = state(&service).await;
    assert_eq!(now["starting"]["relay"], "docs");
    assert_eq!(now["starting"]["downloading"], json!(false));
    // Stopping the hive's own relay by its name, as the stop dialog does once
    // the state counts the starting relay, stops only that relay.
    assert_eq!(send(&service, stop(Some("bees"))).await, "");
    assert!(!hive.one("bees").runs, "the hive's own relay runs");
    hive.answer("start docs");
    assert_eq!(start.await.unwrap(), "");
    assert_eq!(hive.running(), ["docs"]);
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
    // "Start again" is offered after the next login.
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

/// A pause while the relay is still starting is refused, rather than answered
/// with success: no relay is paused, so no page may say "Paused".
#[tokio::test]
async fn a_pause_while_a_relay_starts_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Hivectl::new();
    let service = service(&hive, dir.path(), json!({})).await;
    let start = starting(&hive, &service, "bees").await;
    let answer = send_while_held(&hive, &service, json!({"type": "Pause"}), "start bees").await;
    assert_eq!(
        answer,
        "The relay is still starting; pause it once it runs (PAUSE_WHILE_STARTING)"
    );
    let now = state(&service).await;
    assert_ne!(now["mode"], "Paused", "no relay was paused");
    hive.answer("start bees");
    assert_eq!(start.await.unwrap(), "");
    assert_eq!(hive.running(), ["bees"]);
    // Once it runs, the pause works.
    assert_eq!(send(&service, json!({"type": "Pause"})).await, "");
    assert_eq!(state(&service).await["mode"], "Paused");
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

/// A service with `number` copies of docs, of which docs 2 is being started.
async fn starting_copies(hive: &Arc<Hivectl>, dir: &Path, number: u32) -> Arc<ForagerService> {
    let service = service(hive, dir, json!({"relay_copies": {"docs": number}})).await;
    hive.hold("start docs.2");
    assert_eq!(send(&service, command("Start", "docs")).await, "");
    hive.wait_until_asked("start docs.2").await;
    service
}

async fn wait_until_running(hive: &Hivectl, relays: &[&str]) {
    for _ in 0..1000 {
        if hive.running() == relays {
            // Nothing comes after them.
            settle().await;
            break;
        }
        sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(hive.running(), relays);
}

/// A second command wants the copies too, while the first one starts them.
#[tokio::test]
async fn a_copy_that_is_stopped_while_it_starts_does_not_keep_the_others_away() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Hivectl::new();
    let service = service(&hive, dir.path(), json!({"relay_copies": {"docs": 2}})).await;
    hive.hold("memory ");
    assert_eq!(send(&service, command("Start", "docs")).await, "");
    hive.wait_until_asked("memory ").await;
    let three = json!({"type": "EditRelay", "name": "docs", "copies": 3});
    assert_eq!(send(&service, three).await, "");
    hive.hold("start docs.2");
    hive.answer("memory ");
    hive.wait_until_asked("start docs.2").await;
    let answer = send_while_held(&hive, &service, stop(Some("docs.2")), "start docs.2").await;
    assert_eq!(answer, "");
    wait_until_running(&hive, &["docs", "docs.3"]).await;
    let asked = hive.script.lock().unwrap().asked.clone();
    assert_eq!(asked.iter().filter(|asked| *asked == "start docs.2").count(), 1);
    assert_eq!(state(&service).await.get("copies_short"), None);
}

/// Neither the copy that starts nor those behind it take a task, until "No new
/// tasks" is taken back.
#[tokio::test]
async fn no_new_tasks_holds_back_the_copies_that_have_not_started() {
    for (relay, two, three) in [("bees", "bees.2", "bees.3"), ("docs", "docs.2", "docs.3")] {
        let dir = tempfile::tempdir().unwrap();
        let hive = Hivectl::new();
        let service = service(&hive, dir.path(), json!({"relay_copies": {relay: 3}})).await;
        let start = format!("start {two}");
        hive.hold(&start);
        captured_log::start();
        assert_eq!(send(&service, command("Start", relay)).await, "");
        hive.wait_until_asked(&start).await;
        assert_eq!(send(&service, command("NoNewTasks", relay)).await, "");
        hive.answer(&start);
        wait_until_running(&hive, &[relay]).await;
        assert!(!hive.was_asked(&format!("start {three}")));
        let short = format!("{relay} 2 did not start: No new tasks.");
        assert_eq!(state(&service).await["copies_short"], json!({relay: short}));
        let held = format!("INFO relay start of {two}: not started, No new tasks");
        assert_eq!(captured_log::take(&["not started"]), [held]);
        // Nor does a higher number start one.
        let edit = json!({"type": "EditRelay", "name": relay, "copies": 4});
        assert_eq!(send(&service, edit).await, "");
        wait_until_running(&hive, &[relay]).await;
        assert_eq!(state(&service).await["copies_short"], json!({relay: short}));

        assert_eq!(send(&service, command("AllowNewTasks", relay)).await, "");
        wait_until_running(&hive, &[relay, two, three, &format!("{relay}.4")]).await;
        assert_eq!(state(&service).await.get("copies_short"), None);
        // It holds back no copy that runs, and brings back none that was stopped.
        assert_eq!(send(&service, stop(Some(two))).await, "");
        assert_eq!(send(&service, command("NoNewTasks", relay)).await, "");
        assert_eq!(send(&service, command("AllowNewTasks", relay)).await, "");
        wait_until_running(&hive, &[relay, three, &format!("{relay}.4")]).await;
        assert!(!hive.one(three).drained);
    }
}

/// "No new tasks" is on its way when docs 2 comes up, which has a task already.
#[tokio::test]
async fn a_copy_that_comes_up_during_no_new_tasks_finishes_its_task_only() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Hivectl::new();
    let service = starting_copies(&hive, dir.path(), 2).await;
    hive.give_task("docs.2");
    hive.hold("drain docs");
    let held = later(&service, command("NoNewTasks", "docs"));
    hive.wait_until_asked("drain docs").await;
    hive.answer("start docs.2");
    hive.wait_until_asked("status docs.2").await;
    settle().await;
    hive.answer("drain docs");
    assert_eq!(held.await.unwrap(), "");
    hive.wait_until_asked("drain docs.2").await;
    settle().await;
    let now = state(&service).await;
    assert_eq!(now["relays"][1]["after_task"], "Stop");
    assert_eq!(now["copies_short"]["docs"], "docs 2 did not start: No new tasks.");
    // It goes on once new tasks are allowed again.
    assert_eq!(send(&service, command("AllowNewTasks", "docs")).await, "");
    hive.wait_until_asked("resume docs.2").await;
    settle().await;
    let now = state(&service).await;
    assert_eq!((&now["relays"][1]["after_task"], now.get("copies_short")), (&Value::Null, None));
    assert_eq!(hive.running(), ["docs", "docs.2"]);
}

/// What was held back, or was behind the copy that starts, is given up too.
#[tokio::test]
async fn a_stop_of_every_relay_gives_the_copies_that_wait_up() {
    for no_new_tasks in [true, false] {
        for all in [stop(None), json!({"type": "Quit", "finish_first": true})] {
            let dir = tempfile::tempdir().unwrap();
            let hive = Hivectl::new();
            let service = starting_copies(&hive, dir.path(), 3).await;
            hive.fail("stop docs");
            if no_new_tasks {
                assert_eq!(send(&service, command("NoNewTasks", "docs")).await, "");
            }
            let stopped = press(window(dir.path()).await, all.clone());
            settle().await;
            hive.answer("start docs.2");
            stopped.await.unwrap();
            assert_eq!(send(&service, command("AllowNewTasks", "docs")).await, "");
            wait_until_running(&hive, &["docs"]).await;
            assert!(!hive.was_asked("start docs.3"), "{all}, no new tasks: {no_new_tasks}");
            // The next start of the relay is one for all of them.
            assert_eq!(send(&service, command("Start", "docs")).await, "");
            wait_until_running(&hive, &["docs", "docs.2", "docs.3"]).await;
        }
    }
}

/// A window: it counts as having asked from now on, and sends its command later.
async fn window(dir: &Path) -> ServiceClient {
    ServiceClient::connect(dir).await.unwrap()
}

/// Send `command` from `window` without waiting for its answer.
fn press(window: ServiceClient, command: Value) -> JoinHandle<String> {
    let command: Command = serde_json::from_value(command).unwrap();
    tokio::spawn(async move {
        window.send(command).await.map_or_else(|e| format!("{e:#}"), |_| String::new())
    })
}

/// Time for the service to take what was sent. When it is too short, a test
/// here can only pass where it should fail, never the other way round.
async fn settle() {
    sleep(Duration::from_millis(200)).await;
}

const NONE: [&str; 0] = [];

fn no_new_tasks(on: bool) -> Value {
    json!({"type": if on { "NoNewTasks" } else { "AllowNewTasks" }})
}

/// "Start again" is offered for bees, docs and scan.
fn three_ran() -> Value {
    json!({"lending_for": "bees", "named_running": {"docs": "claude", "scan": "claude"}})
}

#[tokio::test]
async fn a_stop_from_a_window_ends_a_start_that_waits_for_another() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Hivectl::new();
    let service = service(&hive, dir.path(), json!({})).await;
    let first = starting(&hive, &service, "bees").await;
    let waits = press(window(dir.path()).await, command("Start", "docs"));
    settle().await;
    let stopped = press(window(dir.path()).await, stop(None));
    settle().await;
    hive.answer("start bees");
    assert_eq!(first.await.unwrap(), CANCELLED);
    assert_eq!(stopped.await.unwrap(), "");
    assert_eq!(waits.await.unwrap(), CANCELLED);
    assert_eq!(hive.running(), NONE);
}

/// The stop waits until the start it cancels has ended. A start that is asked
/// for meanwhile is none that it gives up.
#[tokio::test]
async fn a_start_that_is_asked_for_after_the_stop_is_started() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Hivectl::new();
    let service = service(&hive, dir.path(), json!({})).await;
    let first = starting(&hive, &service, "bees").await;
    let stopped = press(window(dir.path()).await, stop(None));
    settle().await;
    let next = press(window(dir.path()).await, command("Start", "docs"));
    settle().await;
    hive.hold("list ");
    hive.answer("start bees");
    assert_eq!(first.await.unwrap(), CANCELLED);
    assert_eq!(stopped.await.unwrap(), "");
    hive.answer("list ");
    assert_eq!(next.await.unwrap(), "");
    assert_eq!(hive.running(), ["docs"]);
}

/// The same while the service still looks for relays: both wait for that.
#[tokio::test]
async fn the_order_of_a_stop_and_a_start_is_kept_while_the_service_looks_for_relays() {
    for (kind, stop_first, runs) in [
        ("ResumeLending", false, &[][..]),
        ("Start", true, &["bees"][..]),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let hive = Hivectl::new();
        hive.hold("capabilities ");
        let service = new_service(&hive, dir.path(), three_ran()).await;
        hive.wait_until_asked("capabilities ").await;
        let checks = json!({
            "container_runtime": "Ok", "hivectl": "Ok", "github_signin": "Ok", "claude_signin": "Ok",
        });
        send(&service, json!({"type": "UpdateSetup", "checks": checks})).await;
        let mut both = [json!({"type": kind}), stop(None)];
        if stop_first {
            both.reverse();
        }
        let mut answers = Vec::new();
        for command in both {
            answers.push(press(window(dir.path()).await, command));
            settle().await;
        }
        hive.answer("capabilities ");
        for answer in answers {
            answer.await.unwrap();
        }
        assert_eq!(hive.running(), runs, "{kind}, stop first: {stop_first}");
    }
}

/// "Start again", a start of scan and the stop all wait until the service has
/// looked for relays. bees is next while scan starts, and comes after the stop.
#[tokio::test]
async fn a_stop_ends_resume_lending_while_the_service_looks_for_relays() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Hivectl::new();
    hive.hold("capabilities ");
    hive.hold("start scan");
    let ran = json!({"lending_for": "bees", "named_running": {"docs": "claude"}});
    let service = new_service(&hive, dir.path(), ran).await;
    hive.wait_until_asked("capabilities ").await;
    let checks = json!({
        "container_runtime": "Ok", "hivectl": "Ok", "github_signin": "Ok", "claude_signin": "Ok",
    });
    send(&service, json!({"type": "UpdateSetup", "checks": checks})).await;
    let mut answers = Vec::new();
    for command in [json!({"type": "ResumeLending"}), command("Start", "scan"), stop(None)] {
        answers.push(press(window(dir.path()).await, command));
        settle().await;
    }
    hive.answer("capabilities ");
    hive.wait_until_asked("start scan").await;
    settle().await;
    hive.answer("start scan");
    for (answer, expected) in answers.into_iter().zip([CANCELLED, "", ""]) {
        assert_eq!(answer.await.unwrap(), expected);
    }
    assert_eq!(hive.running(), NONE);
}

/// docs starts, and scan is next. The stop cancels docs, and other commands
/// come before it once docs has ended, so that "Start again" goes on first.
#[tokio::test]
async fn a_stop_during_resume_lending_ends_it() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Hivectl::new();
    let _service = service(&hive, dir.path(), three_ran()).await;
    hive.hold("start docs");
    let resumed = press(window(dir.path()).await, json!({"type": "ResumeLending"}));
    hive.wait_until_asked("start docs").await;
    assert_eq!(hive.running(), ["bees"]);
    let (all, one, two) =
        (window(dir.path()).await, window(dir.path()).await, window(dir.path()).await);
    let stopped = press(all, stop(None));
    settle().await;
    hive.hold("drain bees");
    hive.hold("resume bees");
    let one = press(one, no_new_tasks(true));
    hive.wait_until_asked("drain bees").await;
    hive.answer("start docs");
    hive.wait_until_asked("stop docs").await;
    settle().await;
    let two = press(two, no_new_tasks(false));
    settle().await;
    hive.answer("drain bees");
    hive.wait_until_asked("resume bees").await;
    settle().await;
    hive.answer("resume bees");
    assert_eq!((one.await.unwrap(), two.await.unwrap()), (String::new(), String::new()));
    assert_eq!(stopped.await.unwrap(), "");
    assert_eq!(resumed.await.unwrap(), CANCELLED);
    assert_eq!(hive.running(), NONE);
    assert!(!hive.was_asked("start scan"));
}

/// docs does not stop, so it runs on. It gets no copy after the stop.
#[tokio::test]
async fn a_relay_that_did_not_stop_gets_no_copies_after_the_stop() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Hivectl::new();
    let ran = json!({
        "lending_for": "bees", "named_running": {"docs": "claude"},
        "relay_copies": {"bees": 2, "docs": 2},
    });
    let _service = service(&hive, dir.path(), ran).await;
    hive.hold("start bees.2");
    hive.fail("stop docs");
    let resume = press(window(dir.path()).await, json!({"type": "ResumeLending"}));
    assert_eq!(resume.await.unwrap(), "");
    hive.wait_until_asked("start bees.2").await;
    let stopped = press(window(dir.path()).await, stop(None));
    settle().await;
    hive.answer("start bees.2");
    let answer = stopped.await.unwrap();
    assert!(answer.contains("(RELAY_STOP_FAILED)"), "{answer}");
    settle().await;
    assert_eq!(hive.running(), ["docs"]);
    assert!(!hive.was_asked("start docs.2"));
}

/// Press Start, or "Start again", as `start_contributing` does: it connects, and
/// checks the setup first. `all` is pressed meanwhile.
#[tokio::test]
async fn a_stop_while_the_setup_is_checked_ends_the_start() {
    let quit = json!({"type": "Exit", "finish_first": true, "anyway": false});
    let finish = json!({"type": "Quit", "finish_first": true});
    // The stop leaves nothing to resume, so that is no start that was cancelled.
    for (start, answer) in [
        (command("Start", "docs"), CANCELLED),
        (json!({"type": "ResumeLending"}), ""),
    ] {
        for (all, after_task) in
            [(stop(None), Value::Null), (finish.clone(), json!("Stop")), (quit.clone(), json!("Quit"))]
        {
            let dir = tempfile::tempdir().unwrap();
            let hive = Hivectl::new();
            let service = service(&hive, dir.path(), three_ran()).await;
            hive.give_task("bees");
            assert_eq!(send(&service, command("Start", "bees")).await, "");
            let pressed = window(dir.path()).await;
            assert_eq!(press(window(dir.path()).await, all.clone()).await.unwrap(), "");
            let said = press(pressed, start.clone()).await.unwrap();
            assert_eq!(said, answer, "{start} {all}");
            assert!(!hive.was_asked("start docs") && !hive.was_asked("start scan"), "{start} {all}");
            assert_eq!(state(&service).await["after_task"], after_task, "{start} {all}");
            // A start that is pressed after the stop is none that it ends.
            let again = press(window(dir.path()).await, command("Start", "docs"));
            assert_eq!(again.await.unwrap(), "");
            assert!(hive.one("docs").runs, "{start} {all}");
        }
    }
}

/// The relays that a service started after `dir`'s offers to start again.
async fn offered(dir: &Path) -> String {
    let hive = Hivectl::new();
    let next = tempfile::tempdir().unwrap();
    let service = service(&hive, next.path(), saved(dir)).await;
    state(&service).await["reason"]["LendingPausedAfterRestart"]["action"].to_string()
}

const ALL_THREE: &str = r#""Start again on the Status page starts bees, docs and scan""#;

#[tokio::test]
async fn a_logout_during_resume_lending_forgets_no_relay_and_starts_none() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Hivectl::new();
    let service = service(&hive, dir.path(), three_ran()).await;
    hive.hold("start docs");
    let resumed = press(window(dir.path()).await, json!({"type": "ResumeLending"}));
    hive.wait_until_asked("start docs").await;
    // A crash here leaves this.
    assert_eq!(offered(dir.path()).await, ALL_THREE);
    let ends = service.clone();
    let end = tokio::spawn(async move { ends.shutdown_gracefully().await });
    settle().await;
    hive.answer("start docs");
    end.await.unwrap().unwrap();
    resumed.await.unwrap();
    assert_eq!(hive.running(), NONE);
    assert_eq!(offered(dir.path()).await, ALL_THREE);
}

/// The contributor started one relay alone and did not decide about the others.
#[tokio::test]
async fn a_logout_later_still_offers_what_was_not_decided() {
    for (ran, resumed) in [("bees", false), ("docs", false), ("bees", true)] {
        let dir = tempfile::tempdir().unwrap();
        let hive = Hivectl::new();
        let service = service(&hive, dir.path(), three_ran()).await;
        if resumed {
            // docs does not start, and scan is stopped again.
            hive.fail("start docs");
            assert_ne!(send(&service, json!({"type": "ResumeLending"})).await, "");
            assert_eq!(hive.running(), ["bees", "scan"]);
            assert_eq!(send(&service, stop(Some("scan"))).await, "");
        } else {
            assert_eq!(send(&service, command("Start", ran)).await, "");
        }
        assert_eq!(hive.running(), [ran]);
        // The checks do not take the others away.
        pause();
        sleep(Duration::from_secs(20)).await;
        resume();
        service.shutdown_gracefully().await.unwrap();
        // scan was stopped, which is a decision.
        let says = if resumed {
            r#""Start again on the Status page starts bees and docs""#
        } else {
            ALL_THREE
        };
        assert_eq!(offered(dir.path()).await, says, "{ran}, resumed: {resumed}");
    }
}

/// The relays that run and that `service` does not show.
async fn unseen(hive: &Hivectl, service: &ForagerService) -> Vec<String> {
    let state = state(service).await;
    let rows = state["relays"].as_array().cloned().unwrap_or_default();
    let shown = |name: &String| {
        rows.iter().any(|row| row["name"] == name.as_str() && row["relay"]["status"] != "stopped")
    };
    hive.running().into_iter().filter(|name| !shown(name)).collect()
}

/// hivectl goes on with the start by itself. Later the relay runs: at once, or
/// only after its container image was downloaded.
#[tokio::test]
async fn a_relay_that_starts_while_the_service_is_lost_is_found() {
    let mut wrong = Vec::new();
    for (pressed, comes_up) in [("bees", "bees"), ("docs", "docs"), ("docs", "docs.2")] {
        for downloads in [false, true] {
            let what = format!("{comes_up}, downloads: {downloads}");
            let dir = tempfile::tempdir().unwrap();
            let hive = Hivectl::new();
            let copies = json!({"relay_copies": {"docs": if comes_up == "docs.2" { 2 } else { 1 }}});
            let first = service(&hive, dir.path(), copies).await;
            hive.hold(&format!("start {comes_up}"));
            let _start = later(&first, command("Start", pressed));
            hive.wait_until_asked(&format!("start {comes_up}")).await;
            settle().await;
            // Killed here: this is all that is left of it.
            let left = saved(dir.path());
            // The service of this test cannot be killed: its start ends, so that it
            // does nothing any more and the clock below moves.
            hive.fail(&format!("start {comes_up}"));
            hive.answer(&format!("start {comes_up}"));
            hive.wait_until_asked(&format!("stop {comes_up}")).await;
            let comes = || {
                hive.set(|script| {
                    script.coming.remove(comes_up);
                    script.relays.entry(comes_up.into()).or_default().runs = true;
                });
            };
            if downloads {
                hive.set(|script| _ = script.coming.insert(comes_up.into()));
            } else {
                comes();
            }
            let next_dir = tempfile::tempdir().unwrap();
            let next = service(&hive, next_dir.path(), left).await;
            if downloads {
                pause();
                sleep(Duration::from_secs(20)).await;
                comes();
                sleep(Duration::from_secs(20)).await;
                resume();
            }
            let lost = unseen(&hive, &next).await;
            send(&next, stop(None)).await;
            let after = hive.running();
            if !lost.is_empty() || !after.is_empty() {
                wrong.push(format!("{what}: not shown {lost:?}, runs after Stop all {after:?}"));
            }
        }
    }
    assert_eq!(wrong, [""; 0]);
}

/// The one that is stopped while its image is downloaded, after the crash.
#[tokio::test]
async fn a_stop_reaches_a_relay_that_still_comes_up() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Hivectl::new();
    hive.set(|script| _ = script.coming.insert("docs".into()));
    let ran = json!({"named_running": {"docs": "claude"}});
    let service = service(&hive, dir.path(), ran).await;
    assert_eq!(send(&service, stop(None)).await, "");
    assert_eq!(saved(dir.path())["left_running"], json!(["docs"]));
    let next_dir = tempfile::tempdir().unwrap();
    let left = saved(dir.path());
    let _next = self::service(&hive, next_dir.path(), left).await;
    assert!(hive.was_asked("stop docs"));
}

/// A start that fails leaves nothing behind for a later service.
#[tokio::test]
async fn a_start_that_failed_is_not_remembered() {
    for relay in ["bees", "docs"] {
        let dir = tempfile::tempdir().unwrap();
        let hive = Hivectl::new();
        let service = service(&hive, dir.path(), json!({})).await;
        hive.fail(&format!("start {relay}"));
        assert_ne!(send(&service, command("Start", relay)).await, "");
        let left = saved(dir.path());
        assert_eq!((&left["lending_for"], &left["named_running"]), (&Value::Null, &Value::Null), "{relay}");
        // Nor does one that is cancelled.
        let dir = tempfile::tempdir().unwrap();
        let hive = Hivectl::new();
        let service = self::service(&hive, dir.path(), json!({})).await;
        let start = starting(&hive, &service, relay).await;
        assert_eq!(send_while_held(&hive, &service, stop(Some(relay)), &format!("start {relay}")).await, "");
        assert_eq!(start.await.unwrap(), CANCELLED);
        let left = saved(dir.path());
        assert_eq!((&left["lending_for"], &left["named_running"]), (&Value::Null, &Value::Null), "{relay}");
    }
}

#[tokio::test]
async fn another_hive_is_not_asked_to_resume_the_relays_of_the_one_before() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Hivectl::new();
    hive.inner.add_joined_externally("wasps", "https://hub.example.com");
    let service = service(&hive, dir.path(), three_ran()).await;
    let join = json!({"type": "JoinHive", "hub": "https://hub.example.com", "hive": "wasps"});
    assert_eq!(send(&service, join).await, "");
    let now = state(&service).await;
    assert_eq!((&now["mode"], &now["reason"]), (&json!("Idle"), &Value::Null));
    assert_eq!(saved(dir.path())["named_running"], Value::Null);
    assert_eq!(send(&service, json!({"type": "ResumeLending"})).await, "");
    assert_eq!(hive.running(), NONE);
}
