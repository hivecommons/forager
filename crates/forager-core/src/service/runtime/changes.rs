//! What each relay does, as the service's log says it: one line for a relay
//! whose mode or reason changed, so the log shows when and why lending
//! changed. Kept apart from the runtime that writes it.

use crate::reason::Reason;
use crate::state::{ForagerState, Mode};
use std::collections::BTreeMap;
use std::sync::Mutex;
use tracing::info;

/// The mode and reason code of the joined hive's own relay, under `None`,
/// and of each named relay, under its name.
pub(super) type Logged = BTreeMap<Option<String>, (Mode, &'static str)>;

fn lending(state: &ForagerState) -> Logged {
    let code = |reason: &Option<Reason>| reason.as_ref().map_or("none", Reason::code);
    // The list's first row repeats the single fields when the hive's own
    // relay runs.
    let own_rows = usize::from(state.hive.is_some() && state.relay.is_some());
    let named = state.relays.iter().skip(own_rows);
    std::iter::once((None, (state.mode, code(&state.reason))))
        .chain(named.map(|row| (Some(row.name.clone()), (row.mode, code(&row.reason)))))
        .collect()
}

/// Log each relay whose mode or reason code is not what the log last
/// said, so it shows when and why lending changed.
pub(super) fn log_changes(logged: &Mutex<Logged>, state: &ForagerState) {
    let now = lending(state);
    let mut logged = logged.lock().unwrap_or_else(|e| e.into_inner());
    for (relay, (mode, reason)) in &now {
        if logged.get(relay) == Some(&(*mode, *reason)) {
            continue;
        }
        let of = match relay {
            Some(name) => format!(" of {name}"),
            None => String::new(),
        };
        info!("lending{of}: mode {mode:?}, reason {reason}");
    }
    *logged = now;
}
