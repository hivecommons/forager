//! Desktop notifications for relays that need attention.

use crate::reason::Reason;
use crate::service::notify::sign_in_notice;
use crate::settings::shown_name_beside;
use crate::state::{ForagerState, Mode};

/// A relay in [`several`]: its name, what it is doing and why.
struct Doing<'a> {
    name: &'a str,
    mode: Mode,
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
    let named = state
        .relays
        .iter()
        .chain(&state.ended)
        .filter(|row| row.name != own)
        .map(|row| Doing {
            name: &row.name,
            mode: row.mode,
            reason: row.reason.as_ref(),
        });
    let starts = state
        .starting
        .as_ref()
        .is_some_and(|starting| starting.relay == own);
    let mode = if starts { Mode::Working } else { state.mode };
    let own = Doing {
        name: own,
        mode,
        reason: state.reason.as_ref(),
    };
    let all: Vec<_> = std::iter::once(own).chain(named).collect();
    if all.len() > 1 { all } else { Vec::new() }
}

/// A desktop notification to raise.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub title: String,
    pub body: String,
}

/// Tracks which relays already triggered a desktop notification. A relay
/// can enter attention independently of the other relays on the same hive.
#[derive(Default)]
pub struct AttentionNotices {
    active: std::collections::HashSet<Option<String>>,
}

impl AttentionNotices {
    /// Reports relays newly needing attention and tracks them until they recover
    /// or their reason becomes a sign-in issue. The service announces sign-in
    /// issues separately, once for all relays that share them.
    pub fn update(&mut self, state: &ForagerState) -> Vec<Notice> {
        let needs_own_notice =
            |reason: Option<&Reason>| reason.is_none_or(|reason| sign_in_notice(reason).is_none());
        let own = state.hive.as_ref().map(|hive| hive.hive_name.as_str());
        let relays = several(state);
        let mut active = std::collections::HashSet::new();
        let mut notices = Vec::new();
        if relays.is_empty() {
            if state.mode == Mode::NeedsAttention && needs_own_notice(state.reason.as_ref()) {
                let key = own.map(str::to_owned);
                if !self.active.contains(&key) {
                    notices.push(attention_notice("Forager", state.reason.as_ref()));
                }
                active.insert(key);
            }
        } else {
            for relay in relays.iter().filter(|relay| {
                relay.mode == Mode::NeedsAttention && needs_own_notice(relay.reason)
            }) {
                let key = Some(relay.name.to_owned());
                let already_active = self.active.contains(&key);
                if active.insert(key) && !already_active {
                    notices.push(attention_notice(
                        &shown_name_beside(relay.name, own),
                        relay.reason,
                    ));
                }
            }
        }
        self.active = active;
        notices
    }
}

fn attention_notice(name: &str, reason: Option<&Reason>) -> Notice {
    let body = match reason {
        Some(reason) => match reason.action() {
            Some(action) if !action.is_empty() => format!("{}. {}.", reason.text(), action),
            _ => format!("{}.", reason.text()),
        },
        None => "Open Forager to see what it needs.".to_string(),
    };
    Notice {
        title: format!("{name} needs attention"),
        body,
    }
}
