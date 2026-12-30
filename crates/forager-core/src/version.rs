//! Dotted version numbers, as the hivectl and hive API floors compare them.

use serde::Serialize;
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

/// The commit a program was built from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BuildCommit {
    /// The first 8 characters of its hash.
    pub commit: String,
    /// Whether files were changed after that commit.
    pub modified: bool,
    /// When it was made, as seconds since the Unix epoch.
    pub committed_at: Option<u64>,
}

/// The commit the running program was built from. It is part of the program,
/// so it is about this copy, not about the newest one. `None` when the build
/// was not told: `scripts/build-linux.sh` tells it, a plain `cargo build` does
/// not.
pub fn build_commit() -> Option<BuildCommit> {
    read_commit(option_env!("FORAGER_COMMIT")?, option_env!("FORAGER_COMMIT_TIME"))
}

/// `named` is a commit's hash, with `-modified` after it when files were
/// changed since; `time` is in seconds since the Unix epoch.
fn read_commit(named: &str, time: Option<&str>) -> Option<BuildCommit> {
    let (hash, modified) = match named.strip_suffix("-modified") {
        Some(hash) => (hash, true),
        None => (named, false),
    };
    if !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(BuildCommit {
        commit: hash.get(..8)?.to_string(),
        modified,
        committed_at: time.and_then(|time| time.parse().ok()),
    })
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
    fn a_commit_is_read_from_what_the_build_was_told() {
        let hash = "e193e9d9a1b2c3d4e5f60718293a4b5c6d7e8f90";
        let commit = |modified, committed_at| {
            Some(BuildCommit {
                commit: "e193e9d9".into(),
                modified,
                committed_at,
            })
        };
        assert_eq!(read_commit(hash, Some("1798282120")), commit(false, Some(1798282120)));
        assert_eq!(read_commit(&format!("{hash}-modified"), None), commit(true, None));
        assert_eq!(read_commit(hash, Some("soon")), commit(false, None));
        for unknown in ["", "e193e9d", "not-a-commit", "-modified"] {
            assert_eq!(read_commit(unknown, None), None, "{unknown:?}");
        }
    }

    #[test]
    fn the_program_knows_its_commit_when_the_build_was_told() {
        // scripts/build-linux.sh sets it for the build and the tests alike.
        let told = std::env::var("FORAGER_COMMIT").ok();
        assert_eq!(
            build_commit().map(|build| build.commit),
            told.map(|commit| commit[..8].to_string())
        );
    }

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

    #[test]
    fn year_month_count_numbers_compare_by_number_too() {
        // A version numbered by year, month and count (#920) is newer than
        // the 0.1.0 pre-releases, and a later month is newer even when its
        // text is shorter: 2027.10.0 beats 2027.9.0.
        assert!(version_at_least("2027.1.0", "0.1.0"));
        assert!(version_at_least("2026.12.0", "0.1.0"));
        assert!(version_at_least("2027.10.0", "2027.9.0"));
        assert!(!version_at_least("2027.9.0", "2027.10.0"));
        assert!(!version_at_least("2026.12.5", "2027.1.0"));
    }
}
