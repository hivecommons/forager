//! Running the relay within the quota reserve (issue #14): the quota rules,
//! the hive's version floor, isolation and relay status mapping.

use forager_core::hive::HiveError;
use forager_core::hive::fake::FakeHiveClient;
use forager_core::hive::hivectl::parse_relay_status;
use forager_core::hive::{Hive, RelayQuota, RelayStatus, RelayTask};
use forager_core::reason::{LoginType, Reason};
use forager_core::service::policy::{QuotaVerdict, check_hive_version, quota_verdict};
use forager_core::service::relay::{Poll, Relay, observe, status_reason};
use forager_core::state::{self, Mode};
use std::time::Duration;

const RESERVE: u8 = 20;

fn quota(left: Option<u8>) -> Option<RelayQuota> {
    Some(RelayQuota {
        source: "automatic".into(),
        left_percent: left,
        reserve_percent: Some(RESERVE),
        reset_seconds: Some(3600),
        tool: Some("claude".into()),
        ..RelayQuota::default()
    })
}

fn status(state: &str, quota: Option<RelayQuota>) -> RelayStatus {
    RelayStatus {
        hive: "test-hive".into(),
        status: state.into(),
        readiness: Default::default(),
        idle_reason: Some("no_work".into()),
        login: None,
        current_task: None,
        isolation: Some("podman".into()),
        version: Some("1.2.0".into()),
        quota,
        tasks: None,
        beside: Vec::new(),
        intake_stopped: false,
    }
}

fn fake_with(relay: RelayStatus) -> FakeHiveClient {
    let fake = FakeHiveClient::new();
    fake.set_relay_status(relay);
    fake
}

fn start(
    fake: &FakeHiveClient,
) -> Result<(Relay, forager_core::service::relay::Observation), Reason> {
    let caps = fake.capabilities().unwrap();
    Relay::start(fake, &caps, "test-hive", RESERVE)
}

fn running(poll: Poll) -> forager_core::service::relay::Observation {
    match poll {
        Poll::Running(observation) => observation,
        Poll::Stopped { reason, .. } => panic!("relay stopped: {reason:?}"),
    }
}

fn fixture(name: &str) -> RelayStatus {
    let path = format!("{}/tests/hive_fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    let value: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    parse_relay_status(&value)
}

#[test]
fn at_the_reserve_no_new_task_starts_and_work_resumes_after_the_reset() {
    let fake = fake_with(status("ready", quota(Some(RESERVE))));
    let (mut relay, seen) = start(&fake).unwrap();

    // The relay is held from taking a new task and the window says why.
    assert_eq!(fake.get_relay_status().status, "draining");
    assert_eq!(seen.reason, Some(Reason::quota_reserve_reached()));
    assert_eq!(
        seen.reason.as_ref().unwrap().text(),
        "Quota reserve reached; waiting for reset"
    );
    assert_eq!(seen.mode, Mode::Idle);
    assert_eq!(
        seen.quota.as_ref().map(|q| q.percent_remaining),
        Some(RESERVE)
    );

    // Still at the reserve: the hold stays.
    let seen = running(relay.poll(&fake).unwrap());
    assert_eq!(fake.get_relay_status().status, "draining");
    assert_eq!(seen.reason, Some(Reason::quota_reserve_reached()));

    // The window resets: the hold is released and the reason goes.
    let mut reset = fake.get_relay_status();
    reset.quota = quota(Some(95));
    fake.set_relay_status(reset);
    relay.poll(&fake).unwrap();
    assert_eq!(fake.get_relay_status().status, "working");
    let seen = running(relay.poll(&fake).unwrap());
    assert_ne!(seen.reason, Some(Reason::quota_reserve_reached()));
}

#[test]
fn a_task_in_flight_at_the_reserve_finishes_but_no_new_one_starts() {
    let mut working = status("working", quota(Some(10)));
    working.idle_reason = None;
    working.current_task = Some(RelayTask {
        repository: "owner/repo".into(),
        issue_or_pr: "#7".into(),
        started_at: "2026-12-16T10:00:00Z".into(),
        hold_deadline: None,
    });
    let fake = fake_with(working);
    let caps = fake.capabilities().unwrap();
    let mut relay = Relay::start(&fake, &caps, "test-hive", RESERVE).unwrap().0;
    let seen = running(relay.poll(&fake).unwrap());
    assert_eq!(fake.get_relay_status().status, "draining");
    assert_eq!(seen.mode, Mode::Working);
    assert_eq!(seen.task.map(|t| t.issue_or_pr), Some("#7".to_string()));
    assert_eq!(seen.reason, Some(Reason::quota_reserve_reached()));
}

#[test]
fn the_relays_own_quota_hold_reads_as_reserve_reached() {
    let mut held = status("held", quota(Some(50)));
    held.idle_reason = Some("quota_guard".into());
    let seen = observe(&held, quota_verdict(held.quota.as_ref(), RESERVE), 0);
    assert_eq!(seen.reason, Some(Reason::quota_reserve_reached()));
    assert_eq!(seen.mode, Mode::Idle);

    let mut held = status("ready", quota(Some(50)));
    held.idle_reason = None;
    held.readiness
        .insert("https://hub.example".into(), "quota-held".into());
    let seen = observe(&held, quota_verdict(held.quota.as_ref(), RESERVE), 0);
    assert_eq!(seen.reason, Some(Reason::quota_reserve_reached()));
}

#[test]
fn a_contributors_no_new_tasks_is_not_released_by_a_reset() {
    let fake = fake_with(status("ready", quota(Some(5))));
    let (mut relay, _) = start(&fake).unwrap();
    relay.hold(&fake).unwrap();
    assert_eq!(fake.get_relay_status().status, "draining");

    // The window resets: the contributor's hold stays.
    let mut reset = fake.get_relay_status();
    reset.quota = quota(Some(90));
    fake.set_relay_status(reset);
    relay.poll(&fake).unwrap();
    assert_eq!(fake.get_relay_status().status, "draining");

    // Allowing tasks again releases it.
    relay.release(&fake).unwrap();
    relay.poll(&fake).unwrap();
    assert_eq!(fake.get_relay_status().status, "working");
}

#[test]
fn unreadable_quota_readings() {
    let unprovisioned = RelayQuota {
        source: "unprovisioned".into(),
        ..RelayQuota::default()
    };
    let unknown = RelayQuota {
        state: Some("unknown".into()),
        ..quota(Some(80)).unwrap()
    };
    let stale = RelayQuota {
        state: Some("stale".into()),
        ..quota(Some(80)).unwrap()
    };
    let no_number = quota(None).unwrap();
    let no_source = RelayQuota {
        source: String::new(),
        ..quota(Some(80)).unwrap()
    };
    for reading in [
        None,
        Some(&unprovisioned),
        Some(&unknown),
        Some(&stale),
        Some(&no_number),
        Some(&no_source),
    ] {
        assert_eq!(
            quota_verdict(reading, RESERVE),
            QuotaVerdict::Unreadable,
            "{reading:?}"
        );
    }
    assert!(quota_verdict(quota(Some(21)).as_ref(), RESERVE).allows_new_task());
    // The stricter of the relay's reported reserve and the contributor's
    // applies: a higher relay reserve holds work back...
    let own_reserve = RelayQuota {
        reserve_percent: Some(40),
        ..quota(Some(30)).unwrap()
    };
    assert_eq!(
        quota_verdict(Some(&own_reserve), RESERVE),
        QuotaVerdict::AtReserve {
            left_percent: 30,
            reserve_percent: 40
        }
    );
    // ...and a lower one (a relay started before the contributor raised the
    // reserve) does not weaken the contributor's.
    let lower_reserve = RelayQuota {
        reserve_percent: Some(10),
        ..quota(Some(15)).unwrap()
    };
    assert_eq!(
        quota_verdict(Some(&lower_reserve), RESERVE),
        QuotaVerdict::AtReserve {
            left_percent: 15,
            reserve_percent: RESERVE
        }
    );
}

#[test]
fn a_relay_that_cannot_be_held_for_quota_is_stopped() {
    let fake = fake_with(status("ready", quota(Some(80))));
    let (mut relay, _) = start(&fake).unwrap();
    fake.set_fail(
        "relay_drain",
        forager_core::hive::HiveError::HttpFailed("drain refused".into()),
    );

    let mut spent = fake.get_relay_status();
    spent.quota = quota(Some(RESERVE));
    fake.set_relay_status(spent);
    assert_eq!(
        relay.poll(&fake).unwrap(),
        Poll::Stopped {
            reason: Reason::quota_reserve_reached(),
            relay_stopped: true,
        }
    );
    assert_eq!(fake.get_relay_status().status, "stopped");
}

#[test]
fn with_an_unreadable_quota_the_relay_is_not_left_running_and_the_reason_says_why() {
    for reading in [
        None,
        Some(RelayQuota {
            source: "unprovisioned".into(),
            ..RelayQuota::default()
        }),
    ] {
        let fake = fake_with(status("ready", reading));
        let refused = start(&fake).unwrap_err();
        assert_eq!(refused, Reason::quota_unmeasurable());
        assert_eq!(refused.text(), "Cannot measure quota; not starting work");
        assert_eq!(fake.get_relay_status().status, "stopped");
    }
}

#[test]
fn a_quota_that_becomes_unreadable_holds_new_work() {
    let fake = fake_with(status("ready", quota(Some(80))));
    let (mut relay, seen) = start(&fake).unwrap();
    assert_eq!(seen.reason, Some(Reason::no_work()));
    assert_eq!(fake.get_relay_status().status, "ready");

    let mut lost = fake.get_relay_status();
    lost.quota = Some(RelayQuota {
        state: Some("unknown".into()),
        ..quota(Some(80)).unwrap()
    });
    fake.set_relay_status(lost);
    let seen = running(relay.poll(&fake).unwrap());
    assert_eq!(fake.get_relay_status().status, "draining");
    assert_eq!(seen.reason, Some(Reason::quota_unmeasurable()));
    assert_eq!(seen.mode, Mode::NeedsAttention);
    assert_eq!(seen.quota, None);
}

#[test]
fn every_relay_started_runs_in_a_container_and_shows_it() {
    let (_, seen) = start(&fake_with(status("ready", quota(Some(80))))).unwrap();
    assert_eq!(seen.relay.isolation, "podman");

    for isolation in [None, Some("native"), Some("none"), Some("")] {
        let mut outside = status("ready", quota(Some(80)));
        outside.isolation = isolation.map(str::to_string);
        let fake = fake_with(outside);
        assert_eq!(
            start(&fake).unwrap_err(),
            Reason::runtime_missing(),
            "{isolation:?}"
        );
        assert_eq!(fake.get_relay_status().status, "stopped");
    }
}

#[test]
fn a_relay_that_leaves_its_container_is_stopped() {
    let fake = fake_with(status("ready", quota(Some(80))));
    let (mut relay, _) = start(&fake).unwrap();
    let mut outside = fake.get_relay_status();
    outside.isolation = Some("native".into());
    fake.set_relay_status(outside);
    assert_eq!(
        relay.poll(&fake).unwrap(),
        Poll::Stopped {
            reason: Reason::runtime_missing(),
            relay_stopped: true,
        }
    );
    assert_eq!(fake.get_relay_status().status, "stopped");
}

#[test]
fn every_relay_command_names_the_relay_it_means() {
    // `hivectl relay status <name>` (and every other relay verb) takes the
    // profile or relay name; without one hivectl answers a usage error.
    let fake = fake_with(status("ready", quota(Some(80))));
    let (mut relay, _) = start(&fake).unwrap();
    relay.poll(&fake).unwrap();
    let mut reset = fake.get_relay_status();
    reset.quota = quota(Some(RESERVE));
    fake.set_relay_status(reset);
    relay.poll(&fake).unwrap();
    let mut above = fake.get_relay_status();
    above.quota = quota(Some(90));
    fake.set_relay_status(above);
    relay.poll(&fake).unwrap();

    let names = fake.relay_status_names();
    assert!(!names.is_empty());
    assert!(
        names.iter().all(|name| name == "test-hive"),
        "relay status asked about {names:?}"
    );
}

#[test]
fn a_relay_whose_stop_fails_is_not_shown_as_stopped() {
    let fake = fake_with(status("ready", quota(Some(80))));
    let (mut relay, _) = start(&fake).unwrap();
    fake.set_fail(
        "relay_stop",
        forager_core::hive::HiveError::HttpFailed("stop refused".into()),
    );
    let mut outside = fake.get_relay_status();
    outside.isolation = Some("native".into());
    fake.set_relay_status(outside);
    assert_eq!(
        relay.poll(&fake).unwrap(),
        Poll::Stopped {
            reason: Reason::runtime_missing(),
            relay_stopped: false,
        }
    );
}

#[test]
fn hives_below_the_minimum_version_are_refused_before_a_relay_starts() {
    for version in [Some("0.9.3"), None, Some("unknown")] {
        let fake = FakeHiveClient::new();
        fake.set_hive_version(version);
        assert_eq!(
            start(&fake).unwrap_err(),
            Reason::hive_too_old(),
            "{version:?}"
        );
        assert!(!fake.is_relay_started());
    }
    assert!(check_hive_version(Some("1.0")).is_ok());
    assert!(check_hive_version(Some("v1.10.2")).is_ok());
}

#[test]
fn a_hivectl_without_relay_control_starts_nothing() {
    let fake = FakeHiveClient::minimal();
    let caps = fake.capabilities().unwrap();
    assert!(matches!(
        Relay::start(&fake, &caps, "test-hive", RESERVE),
        Err(Reason::FeatureMissing { .. })
    ));
    assert!(!fake.is_relay_started());
}

#[test]
fn recorded_statuses_map_to_states_and_reasons() {
    let verdict = |s: &RelayStatus| quota_verdict(s.quota.as_ref(), RESERVE);

    let ready = fixture("relay_status_ready.json");
    let seen = observe(
        &ready,
        QuotaVerdict::Above {
            left_percent: 80,
            reserve_percent: 20,
        },
        0,
    );
    assert_eq!(
        (seen.mode, seen.reason),
        (Mode::Idle, Some(Reason::no_work()))
    );
    assert_eq!(seen.relay.isolation, "podman");

    let working = fixture("relay_status_working.json");
    let now = forager_core::service::relay::rfc3339_unix("2026-12-16T10:05:00Z").unwrap();
    let seen = observe(
        &working,
        QuotaVerdict::Above {
            left_percent: 80,
            reserve_percent: 20,
        },
        now,
    );
    assert_eq!(seen.mode, Mode::Working);
    assert_eq!(seen.relay.status, state::RelayStatus::Working);
    assert_eq!(seen.task.unwrap().elapsed_seconds, 300);

    let paused = fixture("relay_status_paused.json");
    let seen = observe(&paused, verdict(&paused), 0);
    assert_eq!(
        (seen.mode, seen.reason),
        (Mode::Paused, Some(Reason::paused()))
    );

    let expired = fixture("relay_status_error.json");
    let seen = observe(&expired, verdict(&expired), 0);
    assert_eq!(seen.mode, Mode::NeedsAttention);
    assert_eq!(seen.reason, Some(Reason::login_expired(LoginType::Claude)));
}

#[test]
fn the_documented_status_object_is_read() {
    let data = serde_json::json!({
        "schema": "hive.relay.status/v1",
        "name": "default",
        "hive": "https://hub.example/hive-a",
        "state": "working",
        "reason": null,
        "isolation": { "runtime": "podman", "rootless": true, "capabilities_dropped": true },
        "task": { "id": "ct-1", "repo": "owner/repo", "number": 123, "kind": "issue",
                  "started_at": "2026-12-16T10:00:00Z" },
        "quota": { "source": "automatic", "left_percent": 42, "reserve_percent": 20 }
    });
    let status = parse_relay_status(&data);
    assert_eq!(status.status, "working");
    assert_eq!(status.isolation.as_deref(), Some("podman"));
    let task = status.current_task.as_ref().unwrap();
    assert_eq!(
        (task.repository.as_str(), task.issue_or_pr.as_str()),
        ("owner/repo", "#123")
    );
    assert_eq!(
        quota_verdict(status.quota.as_ref(), RESERVE),
        QuotaVerdict::Above {
            left_percent: 42,
            reserve_percent: 20
        }
    );

    let krun = parse_relay_status(&serde_json::json!({
        "state": "idle", "isolation": { "runtime": "podman", "isolation_class": "microvm-krun" }
    }));
    assert_eq!(krun.isolation.as_deref(), Some("krun"));

    let unprovisioned = parse_relay_status(&serde_json::json!({
        "state": "idle", "quota": { "source": "unprovisioned" }
    }));
    assert_eq!(
        quota_verdict(unprovisioned.quota.as_ref(), RESERVE),
        QuotaVerdict::Unreadable
    );
}

/// hivectl calls a relay stopped while its container image is downloaded.
#[test]
fn a_stopped_relay_that_hivectl_still_starts_says_so() {
    for (supervisor, idle_reason) in [
        (serde_json::json!({ "state": "running", "pid": 42 }), Some("still_starting")),
        (serde_json::json!({ "state": "dead" }), None),
        (serde_json::json!(null), None),
    ] {
        let data = serde_json::json!({ "state": "stopped", "supervisor": supervisor });
        let status = parse_relay_status(&data);
        assert_eq!((status.status.as_str(), status.idle_reason.as_deref()), ("stopped", idle_reason));
    }
}

#[test]
fn a_relay_start_that_fails_is_stopped_again() {
    let fake = FakeHiveClient::new();
    fake.set_fail(
        "relay_start",
        HiveError::HivectlFailed {
            command: "hivectl relay start test-hive".into(),
            code: -1,
            stderr: "timed out after 110s".into(),
        },
    );
    let capabilities = fake.capabilities().unwrap();
    assert!(Relay::start(&fake, &capabilities, "test-hive", RESERVE).is_err());
    // hivectl's detached supervisor may still bring the relay up.
    assert_eq!(fake.get_relay_status().status, "stopped");
}

#[test]
fn a_fractional_quota_reading_is_read_in_whole_percents() {
    let status = parse_relay_status(&serde_json::json!({
        "state": "ready",
        "reason": "no_work",
        "isolation": { "runtime": "podman" },
        "quota": { "source": "file", "left_percent": 42.5, "reserve_percent": 19.2 }
    }));
    let quota = status
        .quota
        .as_ref()
        .expect("a fractional quota reading was dropped");
    assert_eq!(quota.left_percent, Some(42));
    assert_eq!(quota.reserve_percent, Some(20));
    assert_eq!(
        quota_verdict(status.quota.as_ref(), RESERVE),
        QuotaVerdict::Above {
            left_percent: 42,
            reserve_percent: 20
        }
    );
}

#[test]
fn an_expired_github_login_is_named_as_github() {
    let github = parse_relay_status(&serde_json::json!({
        "schema": "hive.relay.status/v1",
        "state": "held",
        "reason": "login_expired",
        "login": "github",
        "isolation": { "runtime": "podman" }
    }));
    assert_eq!(
        status_reason(&github),
        Some(Reason::login_expired(LoginType::Github))
    );
    let ai_tool = parse_relay_status(&serde_json::json!({
        "state": "held",
        "reason": "login_expired",
        "login": "ai_tool",
        "isolation": { "runtime": "podman" }
    }));
    assert_eq!(
        status_reason(&ai_tool),
        Some(Reason::login_expired(LoginType::Claude))
    );
}

#[test]
fn a_relay_that_stopped_by_itself_says_so_and_is_not_called_a_missing_runtime() {
    let fake = fake_with(status("ready", quota(Some(80))));
    let (mut relay, _) = start(&fake).unwrap();

    // What `hivectl relay status <name> -o json` prints once the relay's
    // container is gone: state `stopped` and no `isolation`, which hivectl
    // fills in for a live relay only.
    fake.set_relay_status(parse_relay_status(&serde_json::json!({
        "schema": "hive.relay.status/v1",
        "name": "test-hive",
        "hive": "https://hub.example/test-hive",
        "state": "stopped",
        "task": null
    })));

    match relay.poll(&fake).unwrap() {
        Poll::Stopped {
            reason,
            relay_stopped,
        } => {
            assert_eq!(reason.code(), "RELAY_STOPPED", "{reason:?}");
            assert_eq!(reason.text(), "The relay stopped");
            assert_eq!(reason.action(), Some("Click Start to run it again"));
            assert!(relay_stopped, "a relay that ended is shown as stopped");
        }
        Poll::Running(seen) => panic!("a stopped relay was reported as running: {seen:?}"),
    }
}

#[test]
fn the_reasons_hivectl_prints_are_shown_in_the_window() {
    // The reason the window shows for the status object `hivectl relay
    // status <name> -o json` prints for a running relay in `state` with
    // `reason`. The quota is well above the reserve, so the reason shown is
    // the relay's own.
    let shown = |state: &str, reason: &str| {
        let status = parse_relay_status(&serde_json::json!({
            "schema": "hive.relay.status/v1",
            "name": "test-hive",
            "hive": "https://hub.example/test-hive",
            "state": state,
            "reason": reason,
            "isolation": { "runtime": "podman", "mode": "headless" },
            "task": null,
            "quota": { "source": "automatic", "left_percent": 80, "reserve_percent": 20 },
            "updated_at": "2026-12-16T10:05:00Z"
        }));
        observe(&status, quota_verdict(status.quota.as_ref(), RESERVE), 0).reason
    };

    let cases = [
        // The relay's own quota guard holds it, or the contributor's budget
        // cap does.
        ("held", "quota_held", Reason::quota_reserve_reached()),
        ("held", "budget_hold", Reason::quota_reserve_reached()),
        // A pause made with hivectl, or found after Forager restarted.
        ("paused", "pause_requested", Reason::paused()),
        // hivectl prints the relay's idle reasons with underscores.
        ("idle", "all_subscriptions_disabled", Reason::no_work()),
        ("idle", "no_repositories_selected", Reason::no_work()),
        // The AI tool in the container is not ready, so the relay asks for
        // no work.
        ("idle", "cli_not_ready", Reason::setup_incomplete()),
        // Words that were understood before stay understood.
        ("idle", "no_work", Reason::no_work()),
        ("idle", "handed_back", Reason::handed_back()),
        ("held", "quota_unmeasurable", Reason::quota_unmeasurable()),
        ("held", "login_expired", Reason::login_expired(LoginType::Claude)),
    ];
    let not_understood: Vec<&str> = cases
        .iter()
        .filter(|(state, word, expected)| shown(state, word).as_ref() != Some(expected))
        .map(|(_, word, _)| *word)
        .collect();
    assert!(
        not_understood.is_empty(),
        "reasons hivectl prints that the window does not show: {not_understood:?}"
    );
}

#[test]
fn a_failed_relay_start_says_what_hivectl_said_and_is_not_called_an_incomplete_setup() {
    // The reason Start gives when `hivectl relay start` exits non-zero with
    // `stderr` on its standard error.
    let refused = |stderr: String| {
        let fake = FakeHiveClient::new();
        fake.set_fail(
            "relay_start",
            HiveError::HivectlFailed {
                command: "hivectl relay start test-hive".into(),
                code: 1,
                stderr,
            },
        );
        let capabilities = fake.capabilities().unwrap();
        Relay::start(&fake, &capabilities, "test-hive", RESERVE).unwrap_err()
    };

    // hivectl prints its own error, then the end of the relay's launch log,
    // where the cause is.
    let launch_failure = [
        "Error: start relay test-hive: the relay supervisor exited; see relay-launch.log",
        "Trying to pull registry.example/contributor:latest...",
        "Error: pulling registry.example/contributor:latest: no such host",
        "",
    ]
    .join("\n");
    let reason = refused(launch_failure);
    assert_eq!(reason.code(), "RELAY_START_FAILED", "{reason:?}");
    assert_eq!(reason.text(), "The relay could not be started");
    assert_eq!(
        reason.action(),
        Some("Error: pulling registry.example/contributor:latest: no such host")
    );

    // A very long line is cut to 200 characters.
    let reason = refused("x".repeat(500));
    assert_eq!(reason.action().map(|action| action.chars().count()), Some(200));

    // hivectl said nothing: the action is to try again.
    let reason = refused(" \n".to_string());
    assert_eq!(reason.code(), "RELAY_START_FAILED", "{reason:?}");
    assert_eq!(reason.action(), Some("Try Start again"));

    // Text that carries a GitHub token is never shown. The token is built by
    // concatenation so the source does not look like a bare credential to
    // secret scanners, and the assertion does not print it.
    let token = concat!("ghp_", "aBcDeFgHiJkLmNoPqRsTuVwXyZ0123456789");
    let reason = refused(format!("Error: the push with {token} was refused"));
    assert!(
        reason.action() == Some("Try Start again"),
        "text that carries a token was shown as the action"
    );
}

#[test]
fn a_failed_relay_start_shows_the_line_that_names_the_cause() {
    // What the window shows as the action when `hivectl relay start` exits
    // non-zero with `printed` on its standard error.
    let shown = |printed: &str| {
        let fake = FakeHiveClient::new();
        fake.set_fail(
            "relay_start",
            HiveError::HivectlFailed {
                command: "hivectl relay start test-hive".into(),
                code: 1,
                stderr: printed.to_string(),
            },
        );
        let capabilities = fake.capabilities().unwrap();
        let reason = Relay::start(&fake, &capabilities, "test-hive", RESERVE).unwrap_err();
        assert_eq!(reason.code(), "RELAY_START_FAILED", "{reason:?}");
        reason.action().unwrap_or_default().to_string()
    };

    // Each case: what it is, what hivectl prints, and the line that names
    // the cause. hivectl prints its own error, then the end of the relay's
    // launch log. The log ends with what each program that ran another one
    // says about it: just, once for each recipe, and hivectl's supervisor.
    let cases = [
        (
            "Podman cannot pull the image, launched from a hive checkout",
            r#"
Relay launcher: /home/dev/hive/Justfile
Error: start relay test-hive: the relay supervisor exited before the relay wrote its first status (exit status 1); see /home/dev/.config/hive/instances/test-hive/relay-launch.log
Pulling ghcr.io/hivecommons/hive-contributor:candidate (podman)...
Pull failed — using local image

Trying to pull ghcr.io/hivecommons/hive-contributor:candidate...
Error: unable to copy from source docker://ghcr.io/hivecommons/hive-contributor:candidate: pinging container registry ghcr.io: no such host
error: recipe `contribute-hive` failed with exit code 125
error: recipe `contribute-hive-instance` failed with exit code 125
Error: relay test-hive: exit status 125
"#,
            "Error: unable to copy from source docker://ghcr.io/hivecommons/hive-contributor:candidate: pinging container registry ghcr.io: no such host",
        ),
        (
            "Docker refuses the container, launched from a hive checkout with an older just",
            r#"
Relay launcher: /home/dev/hive/Justfile
Error: start relay test-hive: the relay supervisor exited before the relay wrote its first status (exit status 1); see /home/dev/.config/hive/instances/test-hive/relay-launch.log
Pulling ghcr.io/hivecommons/hive-contributor:candidate (docker)...

docker: Error response from daemon: Conflict. The container name is already in use

Run 'docker run --help' for more information
error: Recipe `contribute-hive` failed with exit code 125
error: Recipe `contribute-hive-instance` failed with exit code 125
Error: relay test-hive: exit status 125
"#,
            "docker: Error response from daemon: Conflict. The container name is already in use",
        ),
        (
            "the container ends at once, launched from a hive checkout",
            r#"
Relay launcher: /home/dev/hive/Justfile
Error: start relay test-hive: the relay supervisor exited before the relay wrote its first status (exit status 1); see /home/dev/.config/hive/instances/test-hive/relay-launch.log
ERROR: the contributor container exited during startup.
  Container: hive-contributor-test-hive
  Runtime:   podman
  Exit code: 1

── Container logs ──
(no logs captured)
────────────────────

Common causes:
  * GH_TOKEN empty/expired  — re-run: just contribute-setup claude
  * config mounts unreadable (rootless docker/podman UID mapping)
  * missing HIVE_REGISTRATION_TOKEN

Re-run with HIVE_KEEP_CONTAINER=true to keep the container for inspection.
error: recipe `contribute-hive` failed with exit code 1
error: recipe `contribute-hive-instance` failed with exit code 1
Error: relay test-hive: exit status 1
"#,
            "ERROR: the contributor container exited during startup.",
        ),
        (
            "the hive checkout is out of date",
            r#"
Relay launcher: /home/dev/hive/Justfile
Error: start relay test-hive: the relay supervisor exited before the relay wrote its first status (exit status 1); see /home/dev/.config/hive/instances/test-hive/relay-launch.log
✗ Version check failed (local: 1111111, latest: 2222222 on v6)
  Run: git pull origin v6
  Or skip: export HIVE_SKIP_VERSION_CHECK=true
error: recipe `check-version` failed with exit code 1
error: recipe `contribute-hive-instance` failed with exit code 1
Error: relay test-hive: exit status 1
"#,
            "✗ Version check failed (local: 1111111, latest: 2222222 on v6)",
        ),
        (
            "the log names the cause without calling it an error",
            r#"
Relay launcher: /home/dev/hive/Justfile
Error: start relay test-hive: the relay supervisor exited before the relay wrote its first status (exit status 1); see /home/dev/.config/hive/instances/test-hive/relay-launch.log
Not set up yet. Run: just contribute-setup <cli>
error: recipe `contribute-hive-instance` failed with exit code 1
Error: relay test-hive: exit status 1
"#,
            "Not set up yet. Run: just contribute-setup <cli>",
        ),
        (
            "hivectl's built-in launcher finds no container runtime",
            r#"
Relay launcher: builtin (contributor image ghcr.io/hivecommons/hive-contributor:candidate)
Error: start relay test-hive: the relay supervisor exited before the relay wrote its first status (exit status 1); see /home/dev/.config/hive/instances/test-hive/relay-launch.log
Error: launch relay test-hive: no container runtime found; install docker or podman, or set HIVE_CONTAINER_RUNTIME
Error: relay test-hive: exit status 1
"#,
            "Error: launch relay test-hive: no container runtime found; install docker or podman, or set HIVE_CONTAINER_RUNTIME",
        ),
        (
            "the hive refuses the relay",
            r#"
Relay launcher: builtin (contributor image ghcr.io/hivecommons/hive-contributor:candidate)
Error: start relay test-hive: the relay supervisor exited before the relay wrote its first status; see /home/dev/.config/hive/instances/test-hive/relay-launch.log
Authentication with wss://hub.example/contribute failed: this hive is closed

Container hive-contributor-test-hive exited with code 1.
"#,
            "Authentication with wss://hub.example/contribute failed: this hive is closed",
        ),
        (
            "the relay writes no status in time",
            r#"
Relay launcher: builtin (contributor image ghcr.io/hivecommons/hive-contributor:candidate)
Error: start relay test-hive: the relay wrote no status within 1m40s; its supervisor is still starting it; see /home/dev/relay-launch.log
Pulling ghcr.io/hivecommons/hive-contributor:candidate (podman)...
"#,
            "Error: start relay test-hive: the relay wrote no status within 1m40s; its supervisor is still starting it; see /home/dev/relay-launch.log",
        ),
        // Nothing names a cause: the last line is shown.
        (
            "the log says only that the launch failed",
            r#"
Relay launcher: /home/dev/hive/Justfile
Error: start relay test-hive: the relay supervisor exited before the relay wrote its first status (exit status 1); see /home/dev/.config/hive/instances/test-hive/relay-launch.log
error: recipe `contribute-hive-instance` failed with exit code 1
Error: relay test-hive: exit status 1
"#,
            "Error: relay test-hive: exit status 1",
        ),
    ];
    let wrong: Vec<String> = cases
        .iter()
        .filter(|(_, printed, cause)| shown(printed) != *cause)
        .map(|(case, printed, _)| format!("{case}: {}", shown(printed)))
        .collect();
    assert!(
        wrong.is_empty(),
        "failed starts whose cause the window does not show:\n{}",
        wrong.join("\n")
    );
}

/// A relay reports its quota only once its publisher has written the first
/// reading, which can be a moment after the relay's first status.
#[test]
fn a_first_quota_reading_that_comes_late_starts_the_relay() {
    for seconds in [2, 11] {
        let fake = FakeHiveClient::new();
        fake.set_late_reading(Duration::from_secs(seconds), quota(Some(80)).unwrap());

        let started = start(&fake);
        assert!(
            started.is_ok(),
            "the relay was stopped before its first quota reading: {:?}",
            started.err()
        );
        let (relay, seen) = started.unwrap();
        assert_eq!(seen.quota.map(|quota| quota.percent_remaining), Some(80));
        assert_eq!(seen.mode, Mode::Idle);
        assert_eq!(seen.reason, None);
        assert_eq!(fake.open_waits(), 0, "the relay could take a task while Forager waited");
        // Forager's own hold is over: the relay takes work, and is not
        // taken for one the contributor paused.
        assert_eq!(fake.get_relay_status().status, "working");
        assert!(!relay.is_paused());
    }
}

/// A late reading at the reserve holds the relay, as an early one does.
#[test]
fn a_first_quota_reading_that_comes_late_at_the_reserve_holds_the_relay() {
    let fake = FakeHiveClient::new();
    fake.set_late_reading(Duration::from_secs(2), quota(Some(0)).unwrap());

    let started = start(&fake);
    assert!(
        started.is_ok(),
        "the relay was stopped before its first quota reading: {:?}",
        started.err()
    );
    let (relay, seen) = started.unwrap();
    assert_eq!(seen.reason, Some(Reason::quota_reserve_reached()));
    assert_eq!(seen.mode, Mode::Idle);
    assert_eq!(fake.open_waits(), 0, "the relay could take a task while Forager waited");
    assert_ne!(fake.get_relay_status().status, "stopped");
    assert_ne!(fake.get_relay_status().status, "working");
    assert!(!relay.is_paused());
}

/// A reading that never comes still stops the relay, after a limit.
#[test]
fn a_first_quota_reading_that_never_comes_stops_the_relay_after_the_limit() {
    let fake = fake_with(status("ready", quota(None)));
    assert_eq!(start(&fake).unwrap_err(), Reason::quota_unmeasurable());
    assert_eq!(
        fake.waited(),
        Duration::from_secs(20),
        "the relay was not given 20 s for its first quota reading"
    );
    assert_eq!(fake.open_waits(), 0, "the relay could take a task while Forager waited");
    assert_eq!(fake.get_relay_status().status, "stopped");
}

/// A relay that cannot be held is stopped at once: it could take a task that
/// nothing measures.
#[test]
fn a_relay_that_cannot_be_held_is_not_waited_for() {
    let fake = FakeHiveClient::new();
    fake.set_late_reading(Duration::from_secs(2), quota(Some(80)).unwrap());
    fake.set_fail("relay_drain", HiveError::Other("boom".into()));
    assert_eq!(start(&fake).unwrap_err(), Reason::quota_unmeasurable());
    assert_eq!(fake.waited(), Duration::ZERO);
    assert_eq!(fake.get_relay_status().status, "stopped");
}
