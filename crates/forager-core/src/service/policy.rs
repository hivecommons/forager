//! When Forager lets a relay take new work: the hive's version floor, the
//! quota reading, and the relay's isolation.

use crate::hive::{MIN_HIVE_API_VERSION, RelayQuota, RelayStatus};
use crate::reason::Reason;
use std::cmp::Ordering;

/// Whether dotted version `found` is at least `minimum`. A leading `v` and
/// any pre-release or build suffix are ignored; missing parts count as 0, so
/// `1` equals `1.0.0`. A version with a non-numeric part is never enough.
pub fn version_at_least(found: &str, minimum: &str) -> bool {
    compare_versions(found, minimum).is_some_and(Ordering::is_ge)
}

/// Compare two dotted versions by number, as [`version_at_least`] reads
/// them; `None` when either is not a version.
pub fn compare_versions(a: &str, b: &str) -> Option<Ordering> {
    let (a, b) = (version_parts(a)?, version_parts(b)?);
    let part = |parts: &[u64], i: usize| parts.get(i).copied().unwrap_or(0);
    Some(
        (0..a.len().max(b.len()))
            .map(|i| part(&a, i).cmp(&part(&b, i)))
            .find(|order| order.is_ne())
            .unwrap_or(Ordering::Equal),
    )
}

/// The numeric parts of a version such as `v1.2.3-rc.1+build`.
fn version_parts(version: &str) -> Option<Vec<u64>> {
    let version = version.trim();
    let version = version.strip_prefix('v').unwrap_or(version);
    let core = version.split(['-', '+']).next().unwrap_or_default();
    if core.is_empty() {
        return None;
    }
    core.split('.').map(|part| part.parse().ok()).collect()
}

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
}

impl QuotaVerdict {
    /// Whether a new task may start.
    pub fn allows_new_task(self) -> bool {
        matches!(self, QuotaVerdict::Above { .. })
    }

    /// The reason no new task may start, if one may not.
    pub fn reason(self) -> Option<Reason> {
        match self {
            QuotaVerdict::Above { .. } => None,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_number_not_text() {
        assert!(version_at_least("1.10.0", "1.9"));
        assert!(!version_at_least("1.9.9", "1.10"));
        assert!(version_at_least("v1.0", "1.0.0"));
        assert!(version_at_least("1.0.0-rc.1", "1.0"));
        assert!(!version_at_least("0.9", "1.0"));
        assert!(!version_at_least("unknown", "1.0"));
        assert!(!version_at_least("", "1.0"));
    }
}
