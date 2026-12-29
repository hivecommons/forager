//! Tests for the status surfaces: the tray icon, window title and
//! notifications tell working, paused, idle, needs-attention and a lost
//! service connection apart.

use forager_core::reason::{LoginType, Reason};
use forager_core::service::state_machine::ServiceStateMachine;
use forager_core::state::{ForagerState, KnownBadRelease, Mode, TaskView};
use forager_core::status::{StatusKind, disconnected, fallback_notice, mode_label, surface};
use std::collections::HashSet;

fn state(mode: Mode) -> ForagerState {
    ForagerState {
        mode,
        ..ServiceStateMachine::initial_state()
    }
}

fn with_task(mut state: ForagerState) -> ForagerState {
    state.task = Some(TaskView {
        repository: "example-org/example-repo".to_string(),
        issue_or_pr: "#123".to_string(),
        elapsed_seconds: 60,
        progress: None,
    });
    state
}

#[test]
fn every_mode_maps_to_one_kind_whether_or_not_a_task_runs() {
    assert_eq!(StatusKind::of(Mode::Working, true), StatusKind::Working);
    assert_eq!(StatusKind::of(Mode::Working, false), StatusKind::Working);
    assert_eq!(StatusKind::of(Mode::Draining, true), StatusKind::Working);
    // Draining is entered from idle and paused too, with nothing to
    // finish.
    assert_eq!(StatusKind::of(Mode::Draining, false), StatusKind::Idle);
    assert_eq!(StatusKind::of(Mode::Paused, true), StatusKind::Paused);
    assert_eq!(StatusKind::of(Mode::Paused, false), StatusKind::Paused);
    assert_eq!(StatusKind::of(Mode::Idle, false), StatusKind::Idle);
    assert_eq!(
        StatusKind::of(Mode::NeedsAttention, false),
        StatusKind::NeedsAttention
    );
}

#[test]
fn the_kind_for_a_state_follows_its_mode() {
    assert_eq!(
        surface(&with_task(state(Mode::Draining))).kind,
        StatusKind::Working
    );
    assert_eq!(surface(&state(Mode::Draining)).kind, StatusKind::Idle);
    assert_eq!(surface(&state(Mode::Paused)).kind, StatusKind::Paused);
}

#[test]
fn a_lost_service_connection_has_its_own_surface() {
    let surface = disconnected();
    assert_eq!(surface.kind, StatusKind::Disconnected);
    assert_eq!(surface.title, "Forager — Not connected");
    assert_eq!(surface.summary, "Forager: Not connected");
}

#[test]
fn window_titles_tell_every_mode_apart() {
    let modes = [
        Mode::Working,
        Mode::Draining,
        Mode::Paused,
        Mode::Idle,
        Mode::NeedsAttention,
    ];
    let titles: HashSet<String> = modes
        .iter()
        .map(|&mode| surface(&state(mode)).title)
        .collect();
    assert_eq!(titles.len(), modes.len());
    assert_eq!(surface(&state(Mode::Working)).title, "Forager — Working");
    assert_eq!(
        surface(&state(Mode::NeedsAttention)).title,
        "Forager — Needs attention"
    );
    assert_eq!(mode_label(Mode::Draining), "Finishing the current task");
}

#[test]
fn the_summary_names_the_task_while_working() {
    let mut working = state(Mode::Working);
    working.task = Some(TaskView {
        repository: "example-org/example-repo".to_string(),
        issue_or_pr: "#123".to_string(),
        elapsed_seconds: 60,
        progress: None,
    });
    assert_eq!(
        surface(&working).summary,
        "Forager: Working: example-org/example-repo #123"
    );
}

#[test]
fn the_summary_gives_the_reason_when_not_working() {
    let mut idle = state(Mode::Idle);
    idle.reason = Some(Reason::quota_reserve_reached());
    assert_eq!(
        surface(&idle).summary,
        "Forager: Idle: Quota reserve reached; waiting for reset"
    );
    assert_eq!(surface(&state(Mode::Idle)).summary, "Forager: Idle");
}

#[test]
fn notifies_once_on_entering_needs_attention() {
    let mut attention = state(Mode::NeedsAttention);
    attention.reason = Some(Reason::login_expired(LoginType::Github));

    let notice = fallback_notice(Some(StatusKind::Working), &attention).expect("a notice");
    assert_eq!(notice.title, "Forager needs attention");
    assert_eq!(
        notice.body,
        "GitHub login expired. Sign in to GitHub again from the app."
    );

    // Staying there, or seeing it first when the window opens, raises none.
    assert_eq!(
        fallback_notice(Some(StatusKind::NeedsAttention), &attention),
        None
    );
    assert_eq!(fallback_notice(None, &attention), None);
}

#[test]
fn a_lost_connection_is_not_a_previous_state() {
    // NeedsAttention -> Not connected -> NeedsAttention (a service restart),
    // or a failed first connect followed by NeedsAttention: no notice.
    assert_eq!(
        fallback_notice(Some(StatusKind::Disconnected), &state(Mode::NeedsAttention)),
        None
    );
}

#[test]
fn other_transitions_raise_no_notice() {
    for kind in StatusKind::ALL {
        for mode in [Mode::Working, Mode::Draining, Mode::Paused, Mode::Idle] {
            assert_eq!(fallback_notice(Some(kind), &state(mode)), None);
        }
    }
}

#[test]
fn a_notice_without_a_reason_says_to_open_forager() {
    let notice =
        fallback_notice(Some(StatusKind::Idle), &state(Mode::NeedsAttention)).expect("a notice");
    assert_eq!(notice.body, "Open Forager to see what it needs.");
}

#[test]
fn status_surfaces_agree_with_shared_fixture() {
    #[derive(serde::Deserialize)]
    struct Row {
        mode: Mode,
        task: bool,
        kind: String,
        label: String,
    }
    let rows: Vec<Row> =
        serde_json::from_str(include_str!("../../../tests/fixtures/status-modes.json"))
            .expect("shared status fixture");
    assert_eq!(rows.len(), 7);
    for row in rows {
        let kind = match StatusKind::of(row.mode, row.task) {
            StatusKind::Working => "working",
            StatusKind::Paused => "paused",
            StatusKind::Idle => "idle",
            StatusKind::NeedsAttention => "attention",
            StatusKind::Disconnected => "disconnected",
        };
        assert_eq!(kind, row.kind);
        assert_eq!(mode_label(row.mode), row.label);
    }
}

#[test]
fn the_summary_does_not_say_no_work_while_taking_no_new_tasks() {
    // The service gives every Draining state the NoWork reason.
    let mut no_new_tasks = state(Mode::Draining);
    no_new_tasks.reason = Some(Reason::no_work());
    assert_eq!(
        surface(&no_new_tasks).summary,
        "Forager: Finishing the current task"
    );
    // While the task still runs, the summary names it.
    assert_eq!(
        surface(&with_task(no_new_tasks.clone())).summary,
        "Forager: Finishing the current task: example-org/example-repo #123"
    );
    // Any other reason is still shown.
    no_new_tasks.reason = Some(Reason::login_expired(LoginType::Github));
    assert_eq!(
        surface(&no_new_tasks).summary,
        "Forager: Finishing the current task: GitHub login expired"
    );
    // Outside Draining, NoWork keeps its own sentence.
    let mut idle = state(Mode::Idle);
    idle.reason = Some(Reason::no_work());
    assert_eq!(
        surface(&idle).summary,
        "Forager: Idle: No work available from the hive"
    );
}

/// A relay that asked its hive for a role says so on the tray line; one
/// without a role reads as it always did.
#[test]
fn the_summary_names_the_relays_role_when_it_has_one() {
    let mut working = with_task(state(Mode::Working));
    assert_eq!(
        surface(&working).summary,
        "Forager: Working: example-org/example-repo #123"
    );
    working.relay = Some(forager_core::state::RelayView {
        hive_name: "example-hive".to_string(),
        status: forager_core::state::RelayStatus::Working,
        isolation: "podman".to_string(),
        version: "6.0.0".to_string(),
        role: Some("reviewer".to_string()),
        model: None,
        tasks: None,
        beside: Vec::new(),
    });
    assert_eq!(
        surface(&working).summary,
        "Forager: Working: example-org/example-repo #123 (role: reviewer)"
    );
}

/// A withdrawn running version is said on the tray line and the window
/// title, not only inside the window: with the window closed, those are all
/// a contributor sees of a state that can last for days.
#[test]
fn the_surfaces_say_when_the_running_version_is_withdrawn() {
    let mut working = with_task(state(Mode::Working));
    working.known_bad = Some(KnownBadRelease {
        version: "0.2.1".to_string(),
        install: "0.2.0".to_string(),
    });
    let shown = surface(&working);
    assert_eq!(
        shown.title,
        "Forager — Working (version 0.2.1 has a known problem; install 0.2.0 instead)"
    );
    assert_eq!(
        shown.summary,
        "Forager: Working: example-org/example-repo #123 \
         (version 0.2.1 has a known problem; install 0.2.0 instead)"
    );
    // Without a withdrawal the surfaces read as they always did.
    assert_eq!(surface(&with_task(state(Mode::Working))).title, "Forager — Working");
    assert_eq!(
        surface(&with_task(state(Mode::Working))).summary,
        "Forager: Working: example-org/example-repo #123"
    );
}

/// One line per named relay, each with its name, role and what it is doing;
/// the hive's own relay has no line, since the summary is its line.
#[test]
fn the_surface_carries_one_line_per_named_relay() {
    let mut working = with_task(state(Mode::Working));
    working.hive = Some(forager_core::state::HiveRef {
        hub_url: "https://hub.example.com".to_string(),
        hive_name: "example-hive".to_string(),
        description: None,
        open_work_count: 1,
    });
    working.relays = vec![
        forager_core::state::RelaySummary {
            name: "example-hive".to_string(),
            mode: Mode::Working,
            relay: working.relay.clone(),
            task: working.task.clone(),
            reason: None,
            quota: None,
            role: Some("reviewer".to_string()),
            after_task: None,
        },
        forager_core::state::RelaySummary {
            name: "example-hive-scan".to_string(),
            mode: Mode::Working,
            relay: None,
            task: Some(TaskView {
                repository: "other-org/other-repo".to_string(),
                issue_or_pr: "#7".to_string(),
                elapsed_seconds: 60,
                progress: None,
            }),
            reason: None,
            quota: None,
            role: Some("scanner".to_string()),
            after_task: None,
        },
        forager_core::state::RelaySummary {
            name: "example-hive-ci".to_string(),
            mode: Mode::Paused,
            relay: None,
            task: None,
            reason: Some(Reason::paused()),
            quota: None,
            role: None,
            after_task: None,
        },
    ];
    let surfaced = surface(&working);
    assert_eq!(
        surfaced.relays,
        [
            "example-hive-scan: Working (role: scanner) — other-org/other-repo #7".to_string(),
            "example-hive-ci: Paused — Paused by you".to_string(),
        ]
    );
    // The summary still speaks for the hive's own relay alone.
    assert!(surface(&state(Mode::Idle)).relays.is_empty());
}
