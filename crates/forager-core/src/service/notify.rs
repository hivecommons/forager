//! The desktop notification for an expired login: one per expiry.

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

/// Whether `notice` is a login-expiry notice from [`LoginExpiryNotifier`].
pub fn is_login_notice(notice: &str) -> bool {
    notice.starts_with(PREFIX)
}

/// The text to show in the desktop notification for `notice`.
pub fn notification_body(notice: &str) -> &str {
    notice.strip_prefix(PREFIX).unwrap_or(notice)
}

fn login_name(which: LoginType) -> &'static str {
    match which {
        LoginType::Github => "your GitHub login has expired",
        LoginType::Claude => "your Claude Code login has expired",
    }
}
