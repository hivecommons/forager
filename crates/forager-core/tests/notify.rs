//! Tests for the expired-login, hand-back and withdrawn-release
//! notifications.

use forager_core::reason::{LoginType, Reason};
use forager_core::service::notify::{
    hand_back_notice, is_hand_back_notice, is_known_bad_notice, is_login_notice, known_bad_notice,
    notification_body, LoginExpiryNotifier,
};
use forager_core::state::KnownBadRelease;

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

#[test]
fn a_withdrawn_release_notifies_naming_both_versions() {
    let notice = known_bad_notice(&KnownBadRelease {
        version: "0.2.1".to_string(),
        install: "0.2.0".to_string(),
    });
    assert!(is_known_bad_notice(&notice));
    assert!(!is_login_notice(&notice));
    assert!(!is_hand_back_notice(&notice));
    let body = notification_body(&notice);
    assert!(body.contains("Forager 0.2.1"), "{body}");
    assert!(body.contains("install 0.2.0"), "{body}");
    assert!(body.contains("Forager's releases page"), "{body}");
}

/// A tool signed in to on this computer: its sign-in ending arrives as
/// ToolSignInNeeded (for_tool rewrote LoginExpired, which the notifier used
/// to look for), and still notifies once, with the tool's command.
#[test]
fn a_tool_sign_in_needed_notifies_once_with_its_command() {
    let mut notifier = LoginExpiryNotifier::default();
    let needed = Reason::tool_sign_in_needed("codex login --device-auth");
    let notice = notifier.observe(Some(&needed)).expect("the tool notifies");
    assert!(is_login_notice(&notice));
    let body = notification_body(&notice);
    assert!(body.contains("the AI tool is not signed in"), "{body}");
    assert!(body.contains("Run codex login --device-auth"), "{body}");
    assert_eq!(notifier.observe(Some(&needed)), None);
}

/// The tool's sign-in and a login expiry are different announcements.
#[test]
fn a_tool_sign_in_and_a_login_expiry_each_notify() {
    let mut notifier = LoginExpiryNotifier::default();
    assert!(
        notifier
            .observe(Some(&Reason::tool_sign_in_needed("codex login --device-auth")))
            .is_some()
    );
    assert!(notifier.observe(Some(&Reason::login_expired(LoginType::Github))).is_some());
}

/// Signing in again re-arms the tool's announcement too.
#[test]
fn a_tool_sign_in_needed_notifies_again_after_it_was_fixed() {
    let mut notifier = LoginExpiryNotifier::default();
    let needed = Reason::tool_sign_in_needed("codex login --device-auth");
    assert!(notifier.observe(Some(&needed)).is_some());
    assert_eq!(notifier.observe(None), None);
    assert!(notifier.observe(Some(&needed)).is_some());
}
