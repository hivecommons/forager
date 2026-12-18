//! Desktop notifications: one per login expiry, and one for a paused task
//! handed back to the hive.

use crate::reason::{LoginType, Reason};

/// Text every login-expiry notice starts with, so the service can tell it
/// from other notices.
const PREFIX: &str = "Login expired: ";

/// Remembers which expired login was already announced, so a login that
/// stays expired is announced once, and again only after it was fixed.
#[derive(Debug, Default)]
pub struct LoginExpiryNotifier {
    announced: Option<LoginType>,
}

impl LoginExpiryNotifier {
    /// Look at the current reason. Returns the notice text the first time a
    /// login is seen expired; signing in again (any other reason) re-arms it.
    pub fn observe(&mut self, reason: Option<&Reason>) -> Option<String> {
        match reason {
            Some(Reason::LoginExpired { which, action }) => {
                if self.announced == Some(*which) {
                    return None;
                }
                self.announced = Some(*which);
                Some(format!("{PREFIX}{}. {action}.", login_name(*which)))
            }
            _ => {
                self.announced = None;
                None
            }
        }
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

/// The text to show in the desktop notification for `notice`.
pub fn notification_body(notice: &str) -> &str {
    notice
        .strip_prefix(PREFIX)
        .or_else(|| notice.strip_prefix(HAND_BACK_PREFIX))
        .unwrap_or(notice)
}

fn login_name(which: LoginType) -> &'static str {
    match which {
        LoginType::Github => "your GitHub login has expired",
        LoginType::Claude => "your Claude Code login has expired",
    }
}
