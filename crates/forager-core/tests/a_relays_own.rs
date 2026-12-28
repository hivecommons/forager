//! What belongs to one relay is not taken for another's: the AI tool it is judged
//! by, the sign-in it waits for, and the limits it was started with. And hives that
//! hivectl did not list are not taken for hives that are not there.

use forager_core::hive::fake::FakeHiveClient;
use forager_core::hive::{
    Admission, Hive, HiveError, HiveListing, JoinedHive, RelayModel, RelayStatus, RelayTask,
};
use forager_core::join::CONSENT_STATEMENT_NUMBER;
use forager_core::protocol::{AuthToken, Command, Event};
use forager_core::service::notify::{is_login_notice, notification_body};
use forager_core::service::socket::SocketConfig;
use forager_core::service::{ForagerService, ServiceCommand, ServiceOptions};
use forager_core::state::{Capabilities, HiveRef};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// hivectl with the hives `bees` and `wasps`, and with three relays added to `bees`.
/// Each relay has a status of its own.
fn hivectl() -> Arc<FakeHiveClient> {
    let hive = FakeHiveClient::new();
    hive.add_joined_externally("bees", "https://bees.example.com");
    hive.add_joined_externally("wasps", "https://wasps.example.com");
    hive.set_active_profile("bees");
    let model = RelayModel { model: "gpt-5.5", effort: "high" };
    for (name, tool) in [("review", "codex"), ("scan", "goose"), ("triage", "codex")] {
        hive.hive_add_relay("bees", name, tool, model).unwrap();
    }
    for name in ["bees", "wasps", "review", "scan", "triage"] {
        hive.set_named_relay_status(name, hive.get_relay_status());
    }
    Arc::new(hive)
}

/// The same hivectl, which does not list the hives the first times it is asked.
struct ListsLater {
    hive: Arc<FakeHiveClient>,
    failing: Mutex<u32>,
}

macro_rules! as_before {
    ($($name:ident($($arg:ident: $of:ty),*) -> $answer:ty;)*) => {
        $(fn $name(&self, $($arg: $of),*) -> Result<$answer, HiveError> {
            self.hive.$name($($arg),*)
        })*
    };
}

impl Hive for ListsLater {
    fn joined_hives(&self) -> Result<Vec<JoinedHive>, HiveError> {
        let mut failing = self.failing.lock().unwrap();
        if *failing == 0 {
            return self.hive.joined_hives();
        }
        *failing -= 1;
        Err(HiveError::Other("hivectl did not answer in time".into()))
    }
    as_before! {
        capabilities() -> Capabilities;
        hubs_hives(hub: &str) -> Vec<HiveListing>;
        check_model(hive: &str, tool: &str, model: &str, effort: &str) -> Admission;
        join(hub: &str, hive: &str) -> HiveRef;
        hive_version(hive: &str) -> Option<String>;
        relay_start(name: &str, reserve: u8, role: Option<&str>, model: Option<RelayModel<'_>>) -> ();
        relay_status(name: &str) -> RelayStatus;
        relay_pause(name: &str) -> ();
        relay_resume(name: &str) -> ();
        relay_drain(name: &str) -> ();
        relay_hand_back(name: &str) -> ();
        relay_stop(name: &str) -> ();
        github_sign_in(token: &str) -> ();
    }
}

/// The relay `name` runs without the service, with a task and no usage reading.
fn runs_already(hive: &FakeHiveClient, name: &str) {
    hive.start_relay_externally(name);
    let mut status = hive.relay_status(name).unwrap();
    status.status = "working".into();
    status.current_task = Some(RelayTask {
        repository: "example/repo".into(),
        issue_or_pr: "7".into(),
        started_at: "2026-12-26T10:00:00Z".into(),
        hold_deadline: None,
    });
    status.quota = None;
    hive.set_named_relay_status(name, status);
}

/// Whether hivectl runs the relay `name`.
fn runs(hive: &FakeHiveClient, name: &str) -> bool {
    hive.relay_status(name).unwrap().status != "stopped"
}

/// The relays hivectl runs.
fn all_that_run(hive: &FakeHiveClient) -> Vec<&'static str> {
    ["bees", "wasps", "review", "scan", "triage"].into_iter().filter(|name| runs(hive, name)).collect()
}

/// The settings that are saved in `dir`.
fn saved(dir: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(dir.join("settings.json")).unwrap()).unwrap()
}

/// A service for the hive `bees`, whose settings also have `more`.
async fn service<H: Hive + 'static>(hive: &Arc<H>, dir: &Path, more: Value) -> ForagerService {
    let mut settings = json!({
        "start_at_login": false, "quota_reserve_percent": 20, "chosen_hive": "bees",
        "consent": {"statement": CONSENT_STATEMENT_NUMBER, "given_at": 1_798_000_000},
    });
    settings.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    std::fs::write(dir.join("settings.json"), settings.to_string()).unwrap();
    next_service(hive, dir).await
}

/// A service with the settings that are in `dir`.
async fn next_service<H: Hive + 'static>(hive: &Arc<H>, dir: &Path) -> ForagerService {
    let file = dir.join("settings.json");
    let options = ServiceOptions { hive: Some(hive.clone()), settings_file: Some(file) };
    let config = SocketConfig::in_dir(dir, AuthToken::new());
    let service = ForagerService::start_with(config, options).await.unwrap();
    let checks = json!({
        "container_runtime": "Ok", "hivectl": "Ok", "github_signin": "Ok", "claude_signin": "Ok",
    });
    send(&service, json!({"type": "UpdateSetup", "checks": checks})).await;
    // A command for a relay waits until the search for relays is over.
    let command: Command = serde_json::from_value(json!({"type": "AllowNewTasks"})).unwrap();
    let _ = service.send_command(ServiceCommand::from(command)).await;
    service
}

async fn send(service: &ForagerService, command: Value) {
    let what = command.to_string();
    if let Some(e) = refused(service, command).await {
        panic!("{what}: {e}");
    }
}

/// Why `command` is refused, if it is.
async fn refused(service: &ForagerService, command: Value) -> Option<String> {
    let command: Command = serde_json::from_value(command).unwrap();
    let answer = service.send_command(ServiceCommand::from(command)).await;
    answer.err().map(|e| e.to_string())
}

/// The chosen hive, and why nothing runs.
async fn shown(service: &ForagerService) -> (Option<String>, Option<String>) {
    let state = service.get_state().await;
    let why = state.reason.map(|reason| match reason.action() {
        Some(action) => format!("{}: {action}", reason.code()),
        None => reason.code().to_string(),
    });
    (state.hive.map(|hive| hive.hive_name), why)
}

/// hivectl does not list the hives.
fn no_list(hive: &FakeHiveClient) {
    hive.set_fail("joined_hives", HiveError::Other("hivectl did not answer in time".into()));
}

/// Long enough for the next check of the relays, which comes every 15 seconds.
async fn next_check() {
    tokio::time::sleep(Duration::from_secs(20)).await;
}

/// A service that ended without stopping its relay is followed by one that has the
/// settings `more`, and that gets no list of the hives from hivectl the first
/// `failing` times.
async fn found_later(hive: &Arc<FakeHiveClient>, more: Value, failing: u32) {
    let dir = tempfile::tempdir().unwrap();
    let hive = Arc::new(ListsLater { hive: hive.clone(), failing: failing.into() });
    let _service = service(&hive, dir.path(), more).await;
    for _ in 0..failing {
        next_check().await;
    }
}

/// Pi does not say how much is left, so its relay works without a usage reading.
/// One of Claude Code is stopped without it.
#[tokio::test(start_paused = true)]
async fn a_relay_found_later_is_judged_by_the_ai_tool_of_its_hive() {
    let mut kept = Vec::new();
    for failing in [1, 3] {
        for (own, default) in [("pi", "claude"), ("claude", "pi")] {
            let hive = hivectl();
            runs_already(&hive, "bees");
            let tools = json!({"tool": default, "hive_tools": {"bees": own}, "lending_for": "bees"});
            found_later(&hive, tools, failing).await;
            kept.push((failing, own, runs(&hive, "bees")));
        }
    }
    assert_eq!(kept, [(1, "pi", true), (1, "claude", false), (3, "pi", true), (3, "claude", false)]);
}

/// A relay of another hive was started in a terminal, and that hive is the active
/// one in hivectl. The one of the chosen hive has to go on.
#[tokio::test(start_paused = true)]
async fn the_relay_of_the_chosen_hive_is_the_one_found_later() {
    let mut kept = Vec::new();
    for failing in [1, 3] {
        let hive = hivectl();
        hive.set_active_profile("wasps");
        runs_already(&hive, "bees");
        runs_already(&hive, "wasps");
        found_later(&hive, json!({"tool": "pi", "lending_for": "bees"}), failing).await;
        kept.push((failing, runs(&hive, "bees"), runs(&hive, "wasps")));
    }
    assert_eq!(kept, [(1, true, false), (3, true, false)]);
}

/// The hive and what was lent before come back once hivectl lists the hives, as if it
/// had listed them at once.
#[tokio::test(start_paused = true)]
async fn the_hive_comes_back_when_it_is_listed_later() {
    let (mut at_once, mut later) = (Vec::new(), Vec::new());
    for (lent, still_runs) in [
        (json!({}), None),
        (json!({"lending_for": "bees"}), None),
        (json!({"named_running": {"review": "codex"}}), None),
        (json!({"lending_for": "bees", "named_running": {"review": "codex"}}), None),
        (json!({"named_running": {"review": "codex", "triage": "codex"}}), Some("triage")),
    ] {
        for (listed, came_back) in [(true, &mut at_once), (false, &mut later)] {
            let (hive, dir) = (hivectl(), tempfile::tempdir().unwrap());
            still_runs.inspect(|name| hive.start_relay_externally(name));
            if !listed {
                no_list(&hive);
            }
            let service = service(&hive, dir.path(), lent.clone()).await;
            next_check().await;
            hive.clear_fail("joined_hives");
            next_check().await;
            let shown = shown(&service).await;
            let _ = refused(&service, json!({"type": "ResumeLending"})).await;
            came_back.push((shown, all_that_run(&hive)));
        }
    }
    assert_eq!(later, at_once);
    let resumed: Vec<_> = later.into_iter().map(|(_, run)| run).collect();
    assert_eq!(resumed, [
        vec![],
        vec!["bees"],
        vec!["review"],
        vec!["bees", "review"],
        vec!["review", "triage"],
    ]);
}

/// What ran before is not given up while Forager cannot offer it, although one of the
/// relays still runs and the computer is shut down.
#[tokio::test(start_paused = true)]
async fn what_could_not_be_offered_is_offered_by_the_next_service() {
    let (hive, dir) = (hivectl(), tempfile::tempdir().unwrap());
    hive.start_relay_externally("review");
    no_list(&hive);
    let ran = json!({"review": "codex", "triage": "codex"});
    let lent = json!({"lending_for": "bees", "named_running": ran});
    let first = service(&hive, dir.path(), lent).await;
    next_check().await;
    assert_eq!(saved(dir.path())["named_running"], ran);
    first.shutdown_gracefully().await.unwrap();
    assert!(all_that_run(&hive).is_empty());

    hive.clear_fail("joined_hives");
    let next = next_service(&hive, dir.path()).await;
    send(&next, json!({"type": "ResumeLending"})).await;
    assert_eq!(all_that_run(&hive), ["bees", "review", "triage"]);
}

/// The choice of a hive does what it does at any other time: the same one offers what
/// was lent, and another one stops the relays of the one before, or waits for the task.
#[tokio::test(start_paused = true)]
async fn a_hive_can_be_chosen_before_they_are_listed() {
    let ran = json!({"review": "codex"});
    let lent = json!({"tool": "pi", "lending_for": "bees", "named_running": ran});
    let mut chosen = Vec::new();
    for (name, works) in [("bees", false), ("wasps", false), ("wasps", true)] {
        let (hive, dir) = (hivectl(), tempfile::tempdir().unwrap());
        hive.start_relay_externally("review");
        if works {
            runs_already(&hive, "bees");
        }
        no_list(&hive);
        let service = service(&hive, dir.path(), lent.clone()).await;
        hive.clear_fail("joined_hives");
        let hub = format!("https://{name}.example.com");
        let join = json!({"type": "JoinHive", "hub": hub, "hive": name});
        let refusal = refused(&service, join).await;
        let offers = shown(&service).await.1.is_some_and(|why| why.contains("LENDING_PAUSED"));
        next_check().await;
        let hive_now = shown(&service).await.0.unwrap_or_default();
        let lent = saved(dir.path())["lending_for"].clone();
        chosen.push((hive_now, offers, refusal, all_that_run(&hive), lent));
    }
    let works = "Forager is working for bees. Stop it, or let it finish, before choosing wasps.";
    let works = Some(format!("{works} (SWITCH_WHILE_WORKING)"));
    assert_eq!(chosen, [
        ("bees".into(), true, None, vec!["review"], json!("bees")),
        ("wasps".into(), false, None, vec![], Value::Null),
        ("bees".into(), false, works, vec!["bees", "review"], json!("bees")),
    ]);
}

/// Until then Forager does not say that no hive is joined, and saves nothing. When
/// it takes long, the reason says so.
#[tokio::test(start_paused = true)]
async fn hives_that_are_not_listed_are_not_missing() {
    let (hive, dir) = (hivectl(), tempfile::tempdir().unwrap());
    no_list(&hive);
    let more = json!({"lending_for": "bees", "hive_tools": {"bees": "pi"}});
    let first = service(&hive, dir.path(), more).await;
    let before = saved(dir.path());
    let limits = json!({"memory_gb": 6});
    for command in [
        json!({"type": "Start"}),
        json!({"type": "SetRole", "role": "docs"}),
        json!({"type": "SetModel", "hive": "bees", "model": "gpt-5.5", "effort": "high"}),
        json!({"type": "SetTool", "hive": "bees", "tool": "codex"}),
        json!({"type": "SetLimits", "hive": "bees", "limits": limits}),
        json!({"type": "AddRelay", "name": "docs", "model": "", "effort": ""}),
        json!({"type": "RemoveRelay", "name": "scan"}),
    ] {
        let what = command.to_string();
        assert_eq!(
            refused(&first, command).await.as_deref(),
            Some("Forager is still starting up. Try again in a moment. (START_IN_PROGRESS)"),
            "{what}"
        );
    }
    assert_eq!(shown(&first).await, (None, None), "one list that fails says nothing");
    for _ in 0..4 {
        next_check().await;
    }
    let (_, why) = shown(&first).await;
    assert!(why.is_some_and(|why| why.starts_with("RELAY_STATUS_UNREADABLE: Check that hivectl")));
    assert_eq!(saved(dir.path()), before);
    hive.clear_fail("joined_hives");
    next_check().await;
    let (listed, why) = shown(&first).await;
    assert_eq!(listed.as_deref(), Some("bees"));
    assert!(why.is_some_and(|why| why.starts_with("LENDING_PAUSED_AFTER_RESTART")));

    // Nobody has chosen a hive yet, and hivectl has none.
    let (hive, dir) = (Arc::new(FakeHiveClient::new()), tempfile::tempdir().unwrap());
    no_list(&hive);
    let new = service(&hive, dir.path(), json!({"chosen_hive": null})).await;
    for _ in 0..4 {
        next_check().await;
    }
    assert_eq!(shown(&new).await, (None, None));
    send(&new, json!({"type": "SetTool", "tool": "codex"})).await;
    hive.clear_fail("joined_hives");
    next_check().await;
    let start = refused(&new, json!({"type": "Start"})).await;
    assert_eq!(start.as_deref(), Some("No hive joined (NO_HIVE)"));
}

/// Two AI tools with a sign-in of their own on this computer, one of them used by
/// two relays.
#[tokio::test(start_paused = true)]
async fn each_sign_in_that_ends_is_told_once() {
    let (hive, dir) = (hivectl(), tempfile::tempdir().unwrap());
    let service = service(&hive, dir.path(), json!({})).await;
    for name in ["review", "scan", "triage"] {
        send(&service, json!({"type": "Start", "relay": name})).await;
    }
    let mut events = service.subscribe();
    let mut told = Vec::new();
    for (name, idle_reason) in [
        ("review", Some("login_expired")),
        ("triage", Some("login_expired")),
        ("scan", Some("login_expired")),
        // One is renewed for both relays, and ends again.
        ("triage", None),
        ("review", None),
        ("review", Some("login_expired")),
    ] {
        let mut status = hive.relay_status(name).unwrap();
        status.idle_reason = idle_reason.map(str::to_string);
        hive.set_named_relay_status(name, status);
        next_check().await;
        while let Ok(event) = events.try_recv() {
            match event {
                Event::Notice { reason } if is_login_notice(&reason) => {
                    told.push((name, notification_body(&reason).to_string()));
                }
                _ => {}
            }
        }
    }
    let text = |command: &str| {
        format!("the AI tool is not signed in. Run {command} in a terminal, then start again.")
    };
    let codex = text("codex login --device-auth");
    assert_eq!(told, [
        ("review", codex.clone()),
        ("scan", text("goose configure")),
        ("review", codex),
    ]);
}

/// Forager does not know which limits a relay was given in a terminal.
#[tokio::test]
async fn a_relay_that_ran_before_its_start_has_no_limits_to_show() {
    let (hive, dir) = (hivectl(), tempfile::tempdir().unwrap());
    let limits = json!({"memory_gb": 6, "cpus": 3});
    let service = service(&hive, dir.path(), json!({"default_limits": limits})).await;
    hive.start_relay_externally("bees");
    hive.start_relay_externally("review");
    send(&service, json!({"type": "Start"})).await;
    send(&service, json!({"type": "Start", "relay": "review"})).await;
    assert_eq!(hive.relay_start_calls(), 0, "they ran already");
    let state = serde_json::to_value(service.get_state().await).unwrap();
    assert_eq!(state["started_limits"], Value::Null);

    // One that Forager starts itself has them.
    send(&service, json!({"type": "Quit", "relay": "review", "finish_first": false})).await;
    send(&service, json!({"type": "Start", "relay": "review"})).await;
    assert_eq!(hive.relay_start_calls(), 1);
    let state = serde_json::to_value(service.get_state().await).unwrap();
    assert_eq!(state["started_limits"], json!({"review": limits}));
}
