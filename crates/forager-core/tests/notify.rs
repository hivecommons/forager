//! Tests for the expired-login notification.

use forager_core::reason::{LoginType, Reason};
use forager_core::service::notify::{is_login_notice, notification_body, LoginExpiryNotifier};

#[test]
fn an_expired_login_notifies_once_naming_the_login_and_the_fix() {
    let mut notifier = LoginExpiryNotifier::default();
    let expired = Reason::login_expired(LoginType::Github);
    let notice = notifier.observe(Some(&expired)).expect("first expiry notifies");
    assert!(is_login_notice(&notice));
    let body = notification_body(&notice);
    assert!(body.contains("GitHub"), "{body}");
    assert!(body.contains("Sign in to GitHub again"), "{body}");
    assert_eq!(notifier.observe(Some(&expired)), None);
}

#[test]
fn signing_in_again_clears_it_so_the_next_expiry_notifies() {
    let mut notifier = LoginExpiryNotifier::default();
    let expired = Reason::login_expired(LoginType::Claude);
    assert!(notifier.observe(Some(&expired)).is_some());
    assert_eq!(notifier.observe(None), None);
    let notice = notifier.observe(Some(&expired)).expect("a new expiry notifies");
    assert!(notification_body(&notice).contains("Claude Code"));
}

#[test]
fn other_reasons_do_not_notify() {
    let mut notifier = LoginExpiryNotifier::default();
    assert_eq!(notifier.observe(Some(&Reason::paused())), None);
    assert_eq!(notifier.observe(Some(&Reason::no_work())), None);
}

#[test]
fn a_different_login_expiring_notifies_too() {
    let mut notifier = LoginExpiryNotifier::default();
    assert!(notifier.observe(Some(&Reason::login_expired(LoginType::Claude))).is_some());
    assert!(notifier.observe(Some(&Reason::login_expired(LoginType::Github))).is_some());
}
