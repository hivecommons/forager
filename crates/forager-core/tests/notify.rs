//! Tests for the expired-login and hand-back notifications.

use forager_core::reason::{LoginType, Reason};
use forager_core::service::notify::{
    hand_back_notice, is_hand_back_notice, is_login_notice, notification_body, LoginExpiryNotifier,
};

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

#[test]
fn a_hand_back_notice_names_the_task_and_what_to_do_next() {
    let notice = hand_back_notice(Some("hivecommons/forager #70"), true);
    assert!(is_hand_back_notice(&notice));
    assert!(!is_login_notice(&notice));
    let body = notification_body(&notice);
    assert!(body.contains("hivecommons/forager #70"), "{body}");
    assert!(body.contains("handed back to the hive"), "{body}");
    assert!(body.contains("Click Start"), "{body}");
}

#[test]
fn a_hand_back_that_only_stopped_the_relay_says_the_hive_still_holds_it() {
    let body = hand_back_notice(None, false);
    assert!(body.contains("Your paused task"), "{body}");
    assert!(body.contains("lease runs out"), "{body}");
}
