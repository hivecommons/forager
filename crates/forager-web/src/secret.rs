//! The secret of the running Forager, the one-time tickets that hand it to a
//! browser, and the file through which a second start finds the first.
//!
//! The secret is new at every start. It reaches a browser only as an
//! `HttpOnly` cookie, so no page and no script can read it, and it is never
//! logged. A tab is opened at `/open?ticket=…`; the ticket is good once and
//! for a minute, and is redeemed for the cookie. The secret and the port are
//! also in `browser.json` beside the service's socket, a file only this user
//! can read, so that starting Forager again can ask the one that runs for a
//! ticket instead of starting a second one.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How long a ticket can be redeemed.
pub const TICKET_LIFE: Duration = Duration::from_secs(60);

/// At most this many tickets wait at once; the oldest goes first.
const MAX_TICKETS: usize = 16;

/// 32 random bytes, as 64 hexadecimal digits.
pub fn random_hex() -> String {
    let bytes: [u8; 32] = rand::random();
    hex::encode(bytes)
}

/// Whether `given` is `expected`, taking as long whichever digits differ.
pub fn same(given: &str, expected: &str) -> bool {
    let (given, expected) = (given.as_bytes(), expected.as_bytes());
    if given.len() != expected.len() {
        return false;
    }
    given
        .iter()
        .zip(expected)
        .fold(0u8, |acc, (a, b)| acc | (a ^ b))
        == 0
}

/// Where a one-time ticket leads: a page of Forager's own, or the tab that
/// shows one relay's session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Leads {
    /// The page `next`, on the origin of Forager's pages.
    Page(String),
    /// The session of `relay`, on the origin of the session tabs.
    Session(String),
}

/// The one-time tickets that wait to be redeemed, with where each leads.
#[derive(Default)]
pub struct Tickets {
    waiting: Mutex<HashMap<String, (Instant, Leads)>>,
}

impl Tickets {
    /// A new ticket that leads to `leads`.
    pub fn issue(&self, leads: Leads) -> String {
        let ticket = random_hex();
        let mut waiting = self.waiting.lock().unwrap();
        let now = Instant::now();
        waiting.retain(|_, (at, _)| now.duration_since(*at) < TICKET_LIFE);
        while waiting.len() >= MAX_TICKETS {
            let oldest = waiting
                .iter()
                .min_by_key(|(_, (at, _))| *at)
                .map(|(t, _)| t.clone())
                .unwrap();
            waiting.remove(&oldest);
        }
        waiting.insert(ticket.clone(), (now, leads));
        ticket
    }

    /// Redeem `ticket`: where it leads, once, while it is good.
    pub fn redeem(&self, ticket: &str) -> Option<Leads> {
        self.redeem_at(ticket, Instant::now())
    }

    fn redeem_at(&self, ticket: &str, now: Instant) -> Option<Leads> {
        let (at, leads) = self.waiting.lock().unwrap().remove(ticket)?;
        (now.duration_since(at) < TICKET_LIFE).then_some(leads)
    }
}

/// What a second start reads to reach the Forager that runs.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Running {
    pub port: u16,
    pub secret: String,
    pub pid: u32,
    /// The build of the Forager that wrote this, so that a start of another
    /// build can tell it from its own and replace it. `None` in what a
    /// build before the field existed wrote: those are other builds too.
    #[serde(default)]
    pub build: Option<String>,
}

/// `browser.json` in the directory `dir` of the service's socket.
pub fn running_file(dir: &Path) -> PathBuf {
    dir.join("browser.json")
}

/// Write `running` to `path`, readable by this user only, replacing what an
/// earlier start left. The directory is made only this user's when it is
/// made here.
pub fn write_running(path: &Path, running: &Running) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
    }
    let partial = path.with_extension("json.partial");
    let _ = std::fs::remove_file(&partial);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&partial)?;
    // A umask cannot widen it, but make sure.
    file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    file.write_all(&serde_json::to_vec(running)?)?;
    file.sync_all()?;
    std::fs::rename(&partial, path)?;
    // Flush the rename itself, so a power loss cannot drop the file.
    forager_core::settings::sync_parent_directory(path)
}

/// What `path` says, when it is there, this user's, only theirs, and its
/// process still runs: a file a killed Forager left behind must not speak
/// for it, for the port it names is free then and another program could be
/// listening on it.
pub fn read_running(path: &Path) -> Option<Running> {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::symlink_metadata(path).ok()?;
    let uid = unsafe { libc::getuid() };
    if !meta.is_file() || meta.uid() != uid || meta.mode() & 0o077 != 0 {
        return None;
    }
    let running: Running = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    process_runs(running.pid).then_some(running)
}

/// Whether the process `pid` runs, as the kernel says: `kill` with the
/// signal none asks without sending one. A process of another user counts
/// as not running — this file is only this user's, so its Forager is not
/// that one.
fn process_runs(pid: u32) -> bool {
    pid > 0 && unsafe { libc::kill(pid as libc::pid_t, 0) } == 0
}

/// Remove `path` when it still names this process.
pub fn remove_running(path: &Path) {
    if read_running(path).is_some_and(|r| r.pid == std::process::id()) {
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_start_has_a_new_secret() {
        let (a, b) = (random_hex(), random_hex());
        assert_eq!(a.len(), 64);
        assert_ne!(a, b);
    }

    #[test]
    fn same_compares_the_whole_value() {
        assert!(same("abc", "abc"));
        assert!(!same("abd", "abc"));
        assert!(!same("ab", "abc"));
        assert!(!same("", "abc"));
    }

    #[test]
    fn a_ticket_is_good_once() {
        let tickets = Tickets::default();
        let ticket = tickets.issue(Leads::Page("/index.html".into()));
        assert_eq!(
            tickets.redeem(&ticket),
            Some(Leads::Page("/index.html".into()))
        );
        assert_eq!(tickets.redeem(&ticket), None);
        assert_eq!(tickets.redeem("not-a-ticket"), None);
    }

    #[test]
    fn a_ticket_is_good_for_a_minute() {
        let tickets = Tickets::default();
        let ticket = tickets.issue(Leads::Page("/".into()));
        let later = Instant::now() + TICKET_LIFE + Duration::from_secs(1);
        assert_eq!(tickets.redeem_at(&ticket, later), None);
    }

    #[test]
    fn only_so_many_tickets_wait() {
        let tickets = Tickets::default();
        let first = tickets.issue(Leads::Page("/".into()));
        for _ in 0..MAX_TICKETS {
            tickets.issue(Leads::Page("/".into()));
        }
        assert_eq!(tickets.redeem(&first), None);
        assert_eq!(tickets.waiting.lock().unwrap().len(), MAX_TICKETS);
    }

    #[test]
    fn a_ticket_can_lead_to_a_relay_s_session() {
        let tickets = Tickets::default();
        let ticket = tickets.issue(Leads::Session("Bees".into()));
        assert_eq!(tickets.redeem(&ticket), Some(Leads::Session("Bees".into())));
    }

    #[test]
    fn the_running_file_is_readable_by_this_user_only() {
        use std::os::unix::fs::MetadataExt;
        let dir = tempfile::tempdir().unwrap();
        let path = running_file(&dir.path().join("forager"));
        let running = Running {
            port: 4242,
            secret: random_hex(),
            pid: std::process::id(),
            build: None,
        };
        write_running(&path, &running).unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
        assert_eq!(
            std::fs::metadata(path.parent().unwrap()).unwrap().mode() & 0o777,
            0o700
        );
        assert_eq!(read_running(&path), Some(running));
    }

    #[test]
    fn a_running_file_others_can_read_is_not_trusted() {
        let dir = tempfile::tempdir().unwrap();
        let path = running_file(dir.path());
        let running = Running {
            port: 4242,
            secret: random_hex(),
            pid: 1,
            build: Some("a build".into()),
        };
        write_running(&path, &running).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(read_running(&path), None);
    }

    #[test]
    fn a_running_file_of_a_process_that_is_gone_is_not_trusted() {
        let dir = tempfile::tempdir().unwrap();
        let path = running_file(dir.path());
        // A process that has ended: its pid is the kernel's to give out
        // again, so whatever runs under it later is not the Forager that
        // wrote the file.
        let mut ended = std::process::Command::new("true").spawn().unwrap();
        let pid = ended.id();
        ended.wait().unwrap();
        let running = Running {
            port: 4242,
            secret: random_hex(),
            pid,
            build: None,
        };
        write_running(&path, &running).unwrap();
        assert_eq!(read_running(&path), None);
    }

    #[test]
    fn a_running_file_from_before_builds_were_named_is_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = running_file(dir.path());
        // What an older Forager wrote: no build in it, which reads as one.
        std::fs::write(
            &path,
            format!(
                r#"{{"port":4242,"secret":"{}","pid":{}}}"#,
                random_hex(),
                std::process::id()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(
            read_running(&path).map(|running| running.build),
            Some(None)
        );
    }

    #[test]
    fn only_the_process_it_names_removes_the_running_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = running_file(dir.path());
        let other = Running {
            port: 1,
            secret: random_hex(),
            pid: std::process::id() + 1,
            build: None,
        };
        write_running(&path, &other).unwrap();
        remove_running(&path);
        assert!(path.exists());
        let own = Running {
            pid: std::process::id(),
            ..other
        };
        write_running(&path, &own).unwrap();
        remove_running(&path);
        assert!(!path.exists());
    }
}
