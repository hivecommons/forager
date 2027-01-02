//! Waits that ride out answers a check must not act on at once: a relay
//! hivectl is bringing back after ending its container, and a status that
//! says nothing about the relay because hivectl could not read it.

use super::{Observation, Relay};
use crate::hive::RelayStatus;
use crate::state::{self, Mode, RelayView};
use std::time::Duration;

/// How long a relay whose supervisor is bringing it back — hivectl ended its
/// container and starts a new one, as an update it makes by itself does
/// (`relay start --auto-update`) — may take to come back, before Forager
/// stops it: while it is down, nothing watches its quota. A container that
/// restarts, or an update whose image is already on the computer, fits in
/// this; a slower download does not, and the relay is started again instead.
pub const RESTART_LIMIT: Duration = Duration::from_secs(10 * 60);

/// How long an answer that says nothing about the relay — hivectl could not
/// read what it does — is waited out before Forager stops the relay: while
/// nothing can be read, its quota reserve is not held, so it must not run
/// unwatched for ever.
pub(super) const UNREADABLE_LIMIT: Duration = Duration::from_secs(10 * 60);

/// What the window shows while the relay's supervisor brings it back: the
/// relay is starting, and nothing is known of a task or a quota reading,
/// which the next check reads once it runs again.
pub(super) fn starting_again(relay: &Relay, status: &RelayStatus) -> Observation {
    Observation {
        mode: Mode::Idle,
        reason: None,
        relay: RelayView {
            hive_name: status.hive.clone(),
            status: state::RelayStatus::Starting,
            isolation: String::new(),
            version: status.version.clone().unwrap_or_default(),
            role: relay.role.clone(),
            model: relay.model.clone(),
            tasks: status.tasks,
            beside: Vec::new(),
        },
        task: None,
        quota: None,
        hold_deadline: None,
    }
}
