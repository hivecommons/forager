//! Dotted version numbers, as the hivectl and hive API floors compare them.

use std::cmp::Ordering;
use std::hash::{DefaultHasher, Hasher};
use std::sync::OnceLock;

/// Names the build this process runs, so that a window can tell whether the
/// background service is from the same one. `None` when that is not known.
///
/// It is a hash of the running program file, not something to raise by hand:
/// the app's version stays the same between test builds, and a number that
/// somebody has to raise is forgotten.
pub fn build_id() -> Option<&'static str> {
    static BUILD_ID: OnceLock<Option<String>> = OnceLock::new();
    let read = || {
        // The program this process was started from, also after an update has
        // put another one in its place.
        let program = std::fs::read("/proc/self/exe").ok()?;
        let mut hasher = DefaultHasher::new();
        hasher.write(&program);
        Some(format!("{:016x}", hasher.finish()))
    };
    BUILD_ID.get_or_init(read).as_deref()
}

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
