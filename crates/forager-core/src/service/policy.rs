//! When Forager lets a relay take new work: the hive's version floor, the
//! quota reading, and the relay's isolation.

use crate::hive::{MIN_HIVE_API_VERSION, RelayQuota, RelayStatus};
use crate::reason::Reason;

pub use crate::version::{compare_versions, version_at_least};

/// Refuse a hive below [`MIN_HIVE_API_VERSION`]. A hive that reports no
/// version predates the capabilities document the floor came with, so it is
/// refused too.
pub fn check_hive_version(found: Option<&str>) -> Result<(), Reason> {
    match found {
        Some(version) if version_at_least(version, MIN_HIVE_API_VERSION) => Ok(()),
        _ => Err(Reason::hive_too_old()),
    }
}

/// What the relay's quota reading allows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuotaVerdict {
    /// Quota left is above the reserve.
    Above {
        left_percent: u8,
        reserve_percent: u8,
    },
    /// Quota left is at or below the reserve: no new task until the reset.
    AtReserve {
        left_percent: u8,
        reserve_percent: u8,
    },
    /// No usable reading. Stricter than the relay, which admits work with
    /// only a warning when it has no route to a reading (`unprovisioned`):
    /// Forager starts no task it cannot measure.
    Unreadable,
    /// hive has no way to read what is left of this AI tool's usage. The
    /// relay is given a number of tasks in its place.
    NotReadable,
}

impl QuotaVerdict {
    /// Whether a new task may start.
    pub fn allows_new_task(self) -> bool {
        matches!(self, QuotaVerdict::Above { .. } | QuotaVerdict::NotReadable)
    }

    /// The reason no new task may start, if one may not.
    pub fn reason(self) -> Option<Reason> {
        match self {
            QuotaVerdict::Above { .. } | QuotaVerdict::NotReadable => None,
            QuotaVerdict::AtReserve { .. } => Some(Reason::quota_reserve_reached()),
            QuotaVerdict::Unreadable => Some(Reason::quota_unmeasurable()),
        }
    }
}

/// Reading states that mean the relay has no usable measurement.
const UNUSABLE_READINGS: &[&str] = &[
    "unknown",
    "stale",
    "missing",
    "malformed",
    "error",
    "unprovisioned",
];

/// Judge a relay's quota reading against the contributor's reserve. When the
/// relay reports its own reserve, the stricter (larger) of the two applies:
/// a relay started with a lower reserve must not weaken the contributor's,
/// and a reserve raised while the relay runs takes effect at once.
pub fn quota_verdict(quota: Option<&RelayQuota>, reserve_percent: u8) -> QuotaVerdict {
    let Some(quota) = quota else {
        return QuotaVerdict::Unreadable;
    };
    let unusable =
        |word: &str| UNUSABLE_READINGS.contains(&word.trim().to_ascii_lowercase().as_str());
    if quota.source.trim().is_empty()
        || unusable(&quota.source)
        || quota.state.as_deref().is_some_and(unusable)
    {
        return QuotaVerdict::Unreadable;
    }
    let Some(left_percent) = quota.left_percent.filter(|left| *left <= 100) else {
        return QuotaVerdict::Unreadable;
    };
    let reserve_percent = quota
        .reserve_percent
        .map_or(reserve_percent, |relay| relay.max(reserve_percent))
        .min(100);
    if left_percent <= reserve_percent {
        QuotaVerdict::AtReserve {
            left_percent,
            reserve_percent,
        }
    } else {
        QuotaVerdict::Above {
            left_percent,
            reserve_percent,
        }
    }
}

/// Container runtimes a relay may run tasks in.
const CONTAINER_RUNTIMES: &[&str] = &["podman", "docker", "krun"];

/// The container runtime the relay's tasks run in, or `None` when the relay
/// does not report one: a relay outside a container must not run.
pub fn isolation(status: &RelayStatus) -> Option<String> {
    let runtime = status.isolation.as_deref()?.trim().to_ascii_lowercase();
    CONTAINER_RUNTIMES
        .contains(&runtime.as_str())
        .then_some(runtime)
}
