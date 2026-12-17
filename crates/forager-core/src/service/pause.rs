//! Bound a pause by the task's lease, not the time the user clicked Pause.

use super::relay::{now_unix, rfc3339_unix};
use crate::hive::RelayTask;
use std::time::Duration;

const SAFETY_MARGIN: u64 = 5 * 60;
const ORDINARY_LEASE: u64 = 30 * 60;

/// Time left before Forager should hand back a paused task.
/// A hive that extended the lease reports its deadline. Otherwise use the
/// last progress, or the start time as a conservative lower bound.
pub fn remaining(task: &RelayTask) -> Duration {
    remaining_at(task, now_unix())
}

fn remaining_at(task: &RelayTask, now: u64) -> Duration {
    let lease_end = task
        .hold_deadline
        .as_deref()
        .and_then(rfc3339_unix)
        .or_else(|| {
            task.last_progress_at
                .as_deref()
                .and_then(rfc3339_unix)
                .or_else(|| rfc3339_unix(&task.started_at))
                .map(|progress| progress + ORDINARY_LEASE)
        });
    Duration::from_secs(lease_end.map_or(0, |end| end.saturating_sub(now + SAFETY_MARGIN)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_and_legacy_leases_have_a_five_minute_margin() {
        let now = rfc3339_unix("2026-12-16T10:20:00Z").unwrap();
        let mut task = RelayTask {
            repository: "owner/repo".into(),
            issue_or_pr: "#16".into(),
            started_at: "2026-12-16T10:00:00Z".into(),
            last_progress_at: Some("2026-12-16T10:15:00Z".into()),
            hold_deadline: Some("2026-12-16T11:20:00Z".into()),
        };
        assert_eq!(remaining_at(&task, now).as_secs(), 55 * 60);
        task.hold_deadline = None;
        assert_eq!(remaining_at(&task, now).as_secs(), 20 * 60);
        task.last_progress_at = None;
        assert_eq!(remaining_at(&task, now).as_secs(), 5 * 60);
        assert!(remaining_at(&task, now + 5 * 60).is_zero());
    }
}
