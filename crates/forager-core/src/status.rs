//! What the status surfaces show: the tray icon where the desktop offers a
//! status notifier, and the window title and desktop notifications where it
//! does not. Kept free of any toolkit so the mapping can be tested.

use crate::reason::Reason;
use crate::state::{AfterTask, ForagerState, Mode};

/// The states a contributor can tell apart on every status surface. The
/// first four come from a service mode; [`StatusKind::Disconnected`] is
/// shown while the service connection itself is lost.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StatusKind {
    Working,
    Paused,
    Idle,
    NeedsAttention,
    Disconnected,
}

impl StatusKind {
    /// Every kind, for exhaustive tests and icon generation.
    pub const ALL: [StatusKind; 5] = [
        StatusKind::Working,
        StatusKind::Paused,
        StatusKind::Idle,
        StatusKind::NeedsAttention,
        StatusKind::Disconnected,
    ];

    /// The kind a service mode shows as, given whether a task is running.
    /// Draining still runs a task, so it shows as working while one does;
    /// its label says it takes no new task. The state machine also enters
    /// Draining from Idle or Paused, where nothing runs and nothing new
    /// will, so without a task it shows the idle ring. Working keeps the
    /// working disc without a task too: the relay is live and takes the
    /// next task between two.
    pub fn of(mode: Mode, task_running: bool) -> Self {
        match (mode, task_running) {
            (Mode::Working, _) | (Mode::Draining, true) => StatusKind::Working,
            (Mode::Draining, false) => StatusKind::Idle,
            (Mode::Paused, _) => StatusKind::Paused,
            (Mode::Idle, _) => StatusKind::Idle,
            (Mode::NeedsAttention, _) => StatusKind::NeedsAttention,
        }
    }
}

/// The words for a mode, as the window title and the Simple View show them.
/// The Simple View (`ui/simple-view-model.ts`) uses the same words.
pub fn mode_label(mode: Mode) -> &'static str {
    match mode {
        Mode::Working => "Working",
        Mode::Draining => "Finishing the current task",
        Mode::Paused => "Paused",
        Mode::Idle => "Idle",
        Mode::NeedsAttention => "Needs attention",
    }
}

/// What every status surface shows for one state snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusSurface {
    pub kind: StatusKind,
    /// The window title, e.g. `Forager — Working`.
    pub title: String,
    /// One line saying what Forager is doing or why it is not: the tray
    /// tooltip and the first, read-only, item of the tray menu.
    pub summary: String,
    /// One line per named relay beside the hive's own — name, role and what
    /// it is doing — for the surfaces that have room for more than one line
    /// (the tray tooltip). Empty while only the hive's own relay runs, whose
    /// state the summary already carries.
    pub relays: Vec<String>,
}

/// The status surfaces for a state snapshot.
pub fn surface(state: &ForagerState) -> StatusSurface {
    let kind = StatusKind::of(state.mode, state.task.is_some());
    let label = mode_label(state.mode);
    let relay_stopped = state
        .relay
        .as_ref()
        .is_some_and(|relay| relay.status == crate::state::RelayStatus::Stopped);
    let detail = match (&state.task, &state.reason) {
        (Some(task), _) if kind == StatusKind::Working => {
            Some(format!("{} {}", task.repository, task.issue_or_pr))
        }
        // The service gives every Draining state the NoWork reason. That is
        // not why nothing new starts, so the label stands alone.
        (_, Some(Reason::NoWork { .. })) if state.mode == Mode::Draining => None,
        // The service keeps the NoWork reason after a quit, and after
        // another hive is chosen. A stopped relay is not waiting for work.
        // The window uses the same words (`stoppedText` in
        // `ui/relay-status.ts`).
        (_, Some(Reason::NoWork { .. })) if state.mode == Mode::Idle && relay_stopped => {
            Some("Not contributing; the relay is stopped".to_string())
        }
        (_, Some(reason)) => Some(reason.text().to_string()),
        _ => None,
    };
    let summary = match detail {
        Some(detail) => format!("Forager: {label}: {detail}"),
        None => format!("Forager: {label}"),
    };
    // "No new tasks" and a stop that waits for its task look the same until
    // here: only the second ends the relay.
    let summary = match state.after_task {
        Some(AfterTask::Stop) => format!("{summary} (stopping when the task is done)"),
        // The task is done, and its relay could not be stopped.
        Some(AfterTask::Quit)
            if state.mode == Mode::NeedsAttention && state.reason.is_none() =>
        {
            format!("{summary} (cannot quit: a relay did not stop)")
        }
        Some(AfterTask::Quit) => format!("{summary} (quitting when the task is done)"),
        None => summary,
    };
    // A relay that asked its hive for an agent role says which, so two
    // relays under one login can be told apart at a glance.
    let summary = match state.relay.as_ref().and_then(|relay| relay.role.as_deref()) {
        Some(role) => format!("{summary} (role: {role})"),
        None => summary,
    };
    let relays = relay_lines(state);
    StatusSurface {
        kind,
        title: format!("Forager — {label}"),
        summary,
        relays,
    }
}

/// One line per named relay, each with its role, state and task. The hive's
/// own relay has no line: the summary is its line.
fn relay_lines(state: &ForagerState) -> Vec<String> {
    state
        .relays
        .iter()
        .filter(|row| state.hive.as_ref().is_none_or(|hive| hive.hive_name != row.name))
        .map(|row| {
            let mut line = format!("{}: {}", row.name, mode_label(row.mode));
            if let Some(role) = &row.role {
                line.push_str(&format!(" (role: {role})"));
            }
            match &row.task {
                Some(task) if matches!(row.mode, Mode::Working | Mode::Draining) => {
                    line.push_str(&format!(" — {} {}", task.repository, task.issue_or_pr));
                }
                _ => {
                    if let Some(reason) = &row.reason {
                        line.push_str(&format!(" — {}", reason.text()));
                    }
                }
            }
            line
        })
        .collect()
}

/// What every status surface shows while the service connection is lost.
/// Not a service state: the window process shows it when it cannot read
/// one. The Simple View uses the same words (`Not connected`).
pub fn disconnected() -> StatusSurface {
    StatusSurface {
        kind: StatusKind::Disconnected,
        title: "Forager — Not connected".to_string(),
        summary: "Forager: Not connected".to_string(),
        relays: Vec::new(),
    }
}

/// A desktop notification to raise.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub title: String,
    pub body: String,
}

/// The notification to raise when there is no tray icon to show the state:
/// one when Forager comes to need attention, none while it stays there and
/// none for the first state seen, which the opening window already shows.
///
/// `previous` is the kind of the last state read from the service.
/// `Disconnected` says nothing about that state, so it counts as no
/// previous state: coming back to needs-attention after a lost connection
/// is not news.
pub fn fallback_notice(previous: Option<StatusKind>, state: &ForagerState) -> Option<Notice> {
    let entered = StatusKind::of(state.mode, state.task.is_some()) == StatusKind::NeedsAttention
        && previous.is_some_and(|kind| {
            kind != StatusKind::NeedsAttention && kind != StatusKind::Disconnected
        });
    if !entered {
        return None;
    }
    let body = match &state.reason {
        Some(reason) => match reason.action() {
            Some(action) if !action.is_empty() => format!("{}. {}.", reason.text(), action),
            _ => format!("{}.", reason.text()),
        },
        None => "Open Forager to see what it needs.".to_string(),
    };
    Some(Notice {
        title: "Forager needs attention".to_string(),
        body,
    })
}
