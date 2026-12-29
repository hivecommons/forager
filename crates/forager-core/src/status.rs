//! What the status surfaces show: the tray icon where the desktop offers a
//! status notifier, and the window title and desktop notifications where it
//! does not. Kept free of any toolkit so the mapping can be tested.

use crate::reason::Reason;
use crate::settings::{shown_name, shown_name_beside};
use crate::state::{AfterTask, ForagerState, KnownBadRelease, Mode};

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
    /// Every kind, for exhaustive tests.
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
    /// will, so without a task it shows as idle. Working stays working
    /// without a task too: the relay is live and takes the next task
    /// between two.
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

/// What every surface appends, in parentheses, when the running Forager
/// version was withdrawn: the faulty version and the one to install
/// instead. The window's Status page says the same with the steps to take
/// (`ui/relay-status.ts`); the tray and the title have room for one line,
/// which names both versions so a contributor with the window closed still
/// learns what to go back to.
fn withdrawal_note(known_bad: &KnownBadRelease) -> String {
    format!(
        "version {} has a known problem; install {} instead",
        known_bad.version, known_bad.install
    )
}

/// A relay in [`several`]: its name, what it is doing and why.
struct Doing<'a> {
    name: &'a str,
    kind: StatusKind,
    reason: Option<&'a Reason>,
}

/// What each relay is doing, the hive's own first, while a named one runs or
/// has ended by itself.
/// Empty when there is only the hive's own. The foot of the sidebar counts the
/// same (`severalKinds` in `ui/simple-view-model.ts`).
fn several(state: &ForagerState) -> Vec<Doing<'_>> {
    let Some(hive) = &state.hive else {
        return Vec::new();
    };
    let own = hive.hive_name.as_str();
    let named = state.relays.iter().chain(&state.ended).filter(|row| row.name != own).map(|row| Doing {
        name: &row.name,
        kind: StatusKind::of(row.mode, row.works()),
        reason: row.reason.as_ref(),
    });
    let starts = state.starting.as_ref().is_some_and(|starting| starting.relay == own);
    let kind = match starts {
        true => StatusKind::Working,
        false => StatusKind::of(state.mode, state.works()),
    };
    let own = Doing { name: own, kind, reason: state.reason.as_ref() };
    let all: Vec<_> = std::iter::once(own).chain(named).collect();
    if all.len() > 1 { all } else { Vec::new() }
}

/// The kind of the relay that counts first of `relays`: one that needs
/// something, or else one that works.
fn first_kind(relays: &[Doing<'_>]) -> Option<StatusKind> {
    [StatusKind::NeedsAttention, StatusKind::Working, StatusKind::Paused, StatusKind::Idle]
        .into_iter()
        .find(|kind| relays.iter().any(|relay| relay.kind == *kind))
}

/// The kind of `state`, of all its relays together.
fn kind_of(state: &ForagerState) -> StatusKind {
    first_kind(&several(state))
        .unwrap_or_else(|| StatusKind::of(state.mode, state.works()))
}

/// What the surfaces say of several relays: the first that needs something, or
/// else how many work.
fn several_surface(state: &ForagerState, relays: &[Doing<'_>]) -> StatusSurface {
    let needs = relays.iter().find(|relay| relay.kind == StatusKind::NeedsAttention);
    let working = relays.iter().filter(|relay| relay.kind == StatusKind::Working).count();
    let own = state.hive.as_ref().map(|hive| hive.hive_name.as_str());
    let (label, why) = match needs {
        Some(relay) => (format!("{} needs attention", shown_name_beside(relay.name, own)), relay.reason),
        None => (format!("{working} of {} relays working", relays.len()), None),
    };
    // A quit waits for the tasks, or for a relay that could not be stopped.
    let quits = state.after_task == Some(AfterTask::Quit);
    let stuck = quits && needs.is_some() && matches!(why, None | Some(Reason::RelayStopFailed { .. }));
    let mut summary = format!("Forager: {label}");
    if let Some(reason) = why.filter(|_| !stuck) {
        summary.push_str(&format!(": {}", reason.text()));
    }
    if stuck {
        summary.push_str(" (cannot quit: a relay did not stop)");
    } else if quits {
        summary.push_str(" (quitting when the task is done)");
    }
    // A withdrawn running version is said here too, not only in the window:
    // with the window closed the tray and the title are all there is.
    let withdrawn = state.known_bad.as_ref().map(withdrawal_note);
    if let Some(note) = &withdrawn {
        summary.push_str(&format!(" ({note})"));
    }
    let title = match &withdrawn {
        Some(note) => format!("Forager — {label} ({note})"),
        None => format!("Forager — {label}"),
    };
    StatusSurface {
        kind: kind_of(state),
        title,
        summary,
        relays: relay_lines(state),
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
    /// state the summary already carries. With named relays the summary is
    /// about all of them.
    pub relays: Vec<String>,
}

/// The status surfaces for a state snapshot.
pub fn surface(state: &ForagerState) -> StatusSurface {
    let relays = several(state);
    // A quit that waits for the task of the hive's own relay names that task.
    let quits = state.after_task == Some(AfterTask::Quit) && state.task.is_some();
    let needs = first_kind(&relays) == Some(StatusKind::NeedsAttention);
    if !relays.is_empty() && (needs || !quits) {
        return several_surface(state, &relays);
    }
    let kind = StatusKind::of(state.mode, state.works());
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
        // Said below, with what it holds up.
        (_, Some(Reason::RelayStopFailed { .. })) if state.after_task == Some(AfterTask::Quit) => {
            None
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
            if state.mode == Mode::NeedsAttention
                && matches!(state.reason, None | Some(Reason::RelayStopFailed { .. })) =>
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
    // A withdrawn running version is said on every surface, as the role and
    // after-task notes are: the window closed for days must not be the only
    // way to learn the build should not be run.
    let withdrawn = state.known_bad.as_ref().map(withdrawal_note);
    let summary = match &withdrawn {
        Some(note) => format!("{summary} ({note})"),
        None => summary,
    };
    let title = match &withdrawn {
        Some(note) => format!("Forager — {label} ({note})"),
        None => format!("Forager — {label}"),
    };
    let relays = relay_lines(state);
    StatusSurface {
        kind,
        title,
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
        .chain(&state.ended)
        .filter(|row| state.hive.as_ref().is_none_or(|hive| hive.hive_name != row.name))
        .map(|row| {
            let mut line = format!("{}: {}", shown_name(&row.name), mode_label(row.mode));
            if let Some(role) = &row.role {
                line.push_str(&format!(" (role: {role})"));
            }
            match &row.task {
                Some(task) if matches!(row.mode, Mode::Working | Mode::Draining) => {
                    line.push_str(&format!(" — {} {}", task.repository, task.issue_or_pr));
                }
                _ => {
                    // Not why a relay takes nothing new that finishes its task.
                    let finishes = row.mode == Mode::Draining;
                    let reason = row.reason.as_ref();
                    if let Some(reason) =
                        reason.filter(|r| !(finishes && matches!(r, Reason::NoWork { .. })))
                    {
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
/// none for the first state seen, which the opening window already shows. With
/// several relays it is about the first that needs something.
///
/// `previous` is the kind of the last state read from the service.
/// `Disconnected` says nothing about that state, so it counts as no
/// previous state: coming back to needs-attention after a lost connection
/// is not news.
pub fn fallback_notice(previous: Option<StatusKind>, state: &ForagerState) -> Option<Notice> {
    let entered = kind_of(state) == StatusKind::NeedsAttention
        && previous.is_some_and(|kind| {
            kind != StatusKind::NeedsAttention && kind != StatusKind::Disconnected
        });
    if !entered {
        return None;
    }
    let relays = several(state);
    let needs = relays.iter().find(|relay| relay.kind == StatusKind::NeedsAttention);
    let own = state.hive.as_ref().map(|hive| hive.hive_name.as_str());
    let (name, reason) = match needs {
        Some(relay) => (shown_name_beside(relay.name, own), relay.reason),
        None => ("Forager".to_string(), state.reason.as_ref()),
    };
    let body = match reason {
        Some(reason) => match reason.action() {
            Some(action) if !action.is_empty() => format!("{}. {}.", reason.text(), action),
            _ => format!("{}.", reason.text()),
        },
        None => "Open Forager to see what it needs.".to_string(),
    };
    Some(Notice {
        title: format!("{name} needs attention"),
        body,
    })
}
