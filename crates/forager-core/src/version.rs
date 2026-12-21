//! Dotted version numbers, as the hivectl and hive API floors compare them.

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
