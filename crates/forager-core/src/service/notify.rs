//! Desktop notifications: one per login expiry or sign-in the AI tool
//! needs, one for a paused task handed back to the hive, and one for a
//! withdrawn release of Forager itself.

use crate::reason::{LoginType, Reason};
use crate::state::KnownBadRelease;

/// Text every sign-in notice starts with, so the service can tell it from
/// other notices.
const PREFIX: &str = "Login expired: ";

/// Remembers which expired logins were already announced, so a login that
/// stays expired is announced once, and again only after it was fixed. Relays
/// that need the same login share its notice.
#[derive(Debug, Default)]
pub struct LoginExpiryNotifier {
    /// The notices for what is expired now.
    announced: Vec<String>,
}

/// The notice for `reason`, if it is about a login, the AI tool's own sign-in on
/// this computer, or its API key. A tool like that shows up as
/// [`Reason::ToolSignInNeeded`] instead of [`Reason::LoginExpired`], because
/// `for_tool` puts its sign-in command in the reason. A tool with an API key
/// shows up as [`Reason::ToolKeyRefused`].
fn sign_in_notice(reason: &Reason) -> Option<String> {
    match reason {
        Reason::LoginExpired { which, action } => {
            Some(format!("{PREFIX}{}. {action}.", login_name(*which)))
        }
        Reason::ToolSignInNeeded { action } => {
            Some(format!("{PREFIX}the AI tool is not signed in. {action}."))
        }
        Reason::ToolKeyRefused { action } => {
            Some(format!("{PREFIX}the AI server refused the API key. {action}."))
        }
        _ => None,
    }
}

impl LoginExpiryNotifier {
    /// [`Self::observe_all`] for a single relay.
    pub fn observe(&mut self, reason: Option<&Reason>) -> Option<String> {
        self.observe_all(reason).pop()
    }

    /// Look at the current reason of every relay. Returns a notice for each
    /// login newly seen expired, tool newly seen as not signed in and key newly
    /// seen refused; one that no relay names any more is re-armed.
    pub fn observe_all<'a>(
        &mut self,
        reasons: impl IntoIterator<Item = &'a Reason>,
    ) -> Vec<String> {
        let mut now: Vec<String> = Vec::new();
        for notice in reasons.into_iter().filter_map(sign_in_notice) {
            if !now.contains(&notice) {
                now.push(notice);
            }
        }
        let new = now.iter().filter(|notice| !self.announced.contains(notice)).cloned().collect();
        self.announced = now;
        new
    }
}

/// Text every hand-back notice starts with, so the service can tell it from
/// other notices.
const HAND_BACK_PREFIX: &str = "Task handed back: ";

/// The notice for a paused task Forager gave up before the hive's hold ran
/// out. `task` names it when known; `released` says whether the hive took it
/// back at once, or keeps it held until its lease runs out because the hand
/// back itself failed and only the relay's stop went through.
pub fn hand_back_notice(task: Option<&str>, released: bool) -> String {
    let task = match task {
        Some(task) => format!("Your paused task {task}"),
        None => "Your paused task".to_string(),
    };
    let fate = if released {
        "was handed back to the hive so someone else can pick it up"
    } else {
        "was given up; the hive releases it when its lease runs out"
    };
    format!(
        "{HAND_BACK_PREFIX}{task} {fate}, because it stayed paused too close to \
         the hive's hold limit. Click Start to take a new task."
    )
}

/// Whether `notice` is a hand-back notice from [`hand_back_notice`].
pub fn is_hand_back_notice(notice: &str) -> bool {
    notice.starts_with(HAND_BACK_PREFIX)
}

/// Whether `notice` is a login-expiry notice from [`LoginExpiryNotifier`].
pub fn is_login_notice(notice: &str) -> bool {
    notice.starts_with(PREFIX)
}

/// Text every withdrawn-release notice starts with, so the service can
/// tell it from other notices.
const WITHDRAWN_PREFIX: &str = "Version withdrawn: ";

/// The notice for a withdrawn release of Forager itself: the faulty
/// version and the one to install instead, the same words the window's
/// Status page shows (`ui/relay-status.ts`). Raised once per withdrawal,
/// by the state machine, when the known-bad list first names the running
/// version.
pub fn known_bad_notice(known_bad: &KnownBadRelease) -> String {
    format!(
        "{WITHDRAWN_PREFIX}Forager {} has a known problem; install {} from Forager's releases page instead.",
        known_bad.version, known_bad.install
    )
}

/// Whether `notice` is a withdrawn-release notice from
/// [`known_bad_notice`].
pub fn is_known_bad_notice(notice: &str) -> bool {
    notice.starts_with(WITHDRAWN_PREFIX)
}

/// The text to show in the desktop notification for `notice`.
pub fn notification_body(notice: &str) -> &str {
    notice
        .strip_prefix(PREFIX)
        .or_else(|| notice.strip_prefix(HAND_BACK_PREFIX))
        .or_else(|| notice.strip_prefix(WITHDRAWN_PREFIX))
        .unwrap_or(notice)
}

fn login_name(which: LoginType) -> &'static str {
    match which {
        LoginType::Github => "your GitHub login has expired",
        LoginType::Claude => "your Claude Code login has expired",
    }
}
