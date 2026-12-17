//! What the status surfaces show: the tray icon where the desktop offers a
//! status notifier, and the window title and desktop notifications where it
//! does not. Kept free of any toolkit so the mapping can be tested.

use crate::state::{ForagerState, Mode};

/// The four states a contributor can tell apart on every status surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StatusKind {
    Working,
    Paused,
    Idle,
    NeedsAttention,
}

impl StatusKind {
    /// Every kind, for exhaustive tests and icon generation.
    pub const ALL: [StatusKind; 4] = [
        StatusKind::Working,
        StatusKind::Paused,
        StatusKind::Idle,
        StatusKind::NeedsAttention,
    ];

    /// The kind a service mode shows as. Draining still runs a task, so it
    /// shows as working; its label says it takes no new task.
    pub fn of(mode: Mode) -> Self {
        match mode {
            Mode::Working | Mode::Draining => StatusKind::Working,
            Mode::Paused => StatusKind::Paused,
            Mode::Idle => StatusKind::Idle,
            Mode::NeedsAttention => StatusKind::NeedsAttention,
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
}

/// The status surfaces for a state snapshot.
pub fn surface(state: &ForagerState) -> StatusSurface {
    let kind = StatusKind::of(state.mode);
    let label = mode_label(state.mode);
    let detail = match (&state.task, &state.reason) {
        (Some(task), _) if kind == StatusKind::Working => {
            Some(format!("{} {}", task.repository, task.issue_or_pr))
        }
        (_, Some(reason)) => Some(reason.text().to_string()),
        _ => None,
    };
    let summary = match detail {
        Some(detail) => format!("Forager: {label}: {detail}"),
        None => format!("Forager: {label}"),
    };
    StatusSurface {
        kind,
        title: format!("Forager — {label}"),
        summary,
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
pub fn fallback_notice(previous: Option<StatusKind>, state: &ForagerState) -> Option<Notice> {
    let entered = StatusKind::of(state.mode) == StatusKind::NeedsAttention
        && previous.is_some_and(|kind| kind != StatusKind::NeedsAttention);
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

/// Width and height of the generated tray icons, in pixels.
pub const ICON_SIZE: u32 = 32;

/// The tray icon for a kind, as `ICON_SIZE`² RGBA pixels. Each kind has its
/// own shape as well as its own colour, so the four can be told apart
/// without colour vision: a filled disc (working), a disc with two bars
/// (paused), a ring (idle) and a disc with an exclamation mark (needs
/// attention).
pub fn icon_rgba(kind: StatusKind) -> Vec<u8> {
    const CLEAR: [u8; 4] = [0, 0, 0, 0];
    const MARK: [u8; 4] = [255, 255, 255, 255];
    let fill: [u8; 4] = match kind {
        StatusKind::Working => [0x2e, 0x7d, 0x32, 0xff],
        StatusKind::Paused => [0x15, 0x65, 0xc0, 0xff],
        StatusKind::Idle => [0x75, 0x75, 0x75, 0xff],
        StatusKind::NeedsAttention => [0xc6, 0x28, 0x28, 0xff],
    };
    let size = ICON_SIZE as usize;
    let centre = ICON_SIZE as f32 / 2.0;
    let mut pixels = Vec::with_capacity(size * size * 4);
    for y in 0..size {
        for x in 0..size {
            let (fx, fy) = (x as f32 + 0.5 - centre, y as f32 + 0.5 - centre);
            let distance = (fx * fx + fy * fy).sqrt();
            let in_disc = distance <= 14.0;
            let pixel = match kind {
                StatusKind::Idle => {
                    if in_disc && distance >= 10.0 {
                        fill
                    } else {
                        CLEAR
                    }
                }
                StatusKind::Working => {
                    if in_disc {
                        fill
                    } else {
                        CLEAR
                    }
                }
                StatusKind::Paused => {
                    let bar =
                        (9..23).contains(&y) && ((10..14).contains(&x) || (18..22).contains(&x));
                    match (in_disc, bar) {
                        (true, true) => MARK,
                        (true, false) => fill,
                        _ => CLEAR,
                    }
                }
                StatusKind::NeedsAttention => {
                    let column = (14..18).contains(&x);
                    let mark = column && ((6..19).contains(&y) || (21..25).contains(&y));
                    match (in_disc, mark) {
                        (true, true) => MARK,
                        (true, false) => fill,
                        _ => CLEAR,
                    }
                }
            };
            pixels.extend_from_slice(&pixel);
        }
    }
    pixels
}
