//! Tests for reason codes and text.

use forager_core::reason::{LoginType, Reason, RoleRefusal};

/// One row of the reason fixture shared with the window's TypeScript tests
/// (`ui/relay-status.test.ts` reads the same file): the stable code, the
/// reason as the service sends it over the socket, and the sentence both
/// sides show for it. This fixture is the single list to extend when a
/// reason variant is added: a row here checks the Rust sentence, and the
/// same row checks the TypeScript one.
#[derive(serde::Deserialize)]
struct Row {
    code: String,
    reason: Reason,
    text: String,
}

fn rows() -> Vec<Row> {
    serde_json::from_str(include_str!("../../../tests/fixtures/reason-text.json"))
        .expect("the shared reason fixture parses")
}

/// Every reason form the service can send is pinned by the shared fixture:
/// the code is the stable one, the sentence is what `Reason::text` says, and
/// an action is always there. LOGIN_EXPIRED appears once per `which` and
/// FEATURE_MISSING once per missing feature, each with its own sentence.
#[test]
fn reasons_match_the_shared_fixture() {
    let rows = rows();
    assert!(rows.len() > 30, "the fixture carries every reason form");
    for row in rows {
        assert_eq!(row.reason.code(), row.code, "stable code of {:?}", row.reason);
        assert_eq!(row.reason.text(), row.text, "sentence of {:?}", row.reason);
        let action = row.reason.action().unwrap_or_default();
        assert!(!action.is_empty(), "action of {:?}", row.reason);
    }
}

#[test]
fn login_expired_distinguishes_which() {
    let github = Reason::login_expired(LoginType::Github);
    let claude = Reason::login_expired(LoginType::Claude);

    assert_eq!(github.code(), claude.code()); // Same code
    assert_ne!(github.text(), claude.text()); // Different text
    assert_ne!(github.action(), claude.action()); // Different action
}

#[test]
fn feature_missing_has_contextual_action() {
    let paused_state = Reason::feature_missing("paused_state");
    let hand_back = Reason::feature_missing("hand_back");
    let login_hold = Reason::feature_missing("login_hold");
    let quota_hold = Reason::feature_missing("quota_hold");
    let hub_desc = Reason::feature_missing("hub_descriptions");

    // Each has a different action describing the fallback
    assert!(paused_state.action().unwrap().contains("25 minutes"));
    assert!(hand_back.action().unwrap().contains("lease expires"));
    assert!(login_hold.action().unwrap().contains("manually"));
    assert!(quota_hold.action().unwrap().contains("unmeasurable"));
    assert!(hub_desc.action().unwrap().contains("names only"));
}

#[test]
fn reason_text_is_plain_language() {
    // No technical jargon, error codes, or internal names in user-facing text
    let reasons = vec![
        Reason::paused(),
        Reason::no_work(),
        Reason::quota_reserve_reached(),
        Reason::quota_unmeasurable(),
        Reason::login_expired(LoginType::Github),
        Reason::model_not_accepted(),
        Reason::hive_too_old(),
        Reason::runtime_missing(),
    ];

    for reason in reasons {
        let text = reason.text();
        // Should not contain technical terms
        assert!(!text.to_lowercase().contains("enum"));
        assert!(!text.to_lowercase().contains("struct"));
        assert!(!text.to_lowercase().contains("variant"));
        assert!(!text.to_lowercase().contains("field"));
        assert!(!text.to_lowercase().contains("json"));
        assert!(!text.to_lowercase().contains("protocol"));
        assert!(!text.to_lowercase().contains("api"));
        assert!(!text.to_lowercase().contains("endpoint"));
        // Should be sentence-like (starts with capital, ends with letter/period)
        assert!(text.chars().next().unwrap().is_uppercase());
    }
}

#[test]
fn reason_serialization() {
    let reason = Reason::paused();
    let json = serde_json::to_string(&reason).unwrap();
    let parsed: Reason = serde_json::from_str(&json).unwrap();
    assert_eq!(reason, parsed);

    // Check the structure includes the action
    assert!(json.contains("Paused"));
    assert!(json.contains("action"));
}

#[test]
fn login_type_serialization() {
    let github = LoginType::Github;
    let claude = LoginType::Claude;

    let github_json = serde_json::to_string(&github).unwrap();
    let claude_json = serde_json::to_string(&claude).unwrap();

    assert_eq!(github_json, "\"github\"");
    assert_eq!(claude_json, "\"claude\"");
}

#[test]
fn relay_features_have_their_own_text_and_action() {
    let control = Reason::feature_missing("relay_control");
    assert_eq!(control.code(), "FEATURE_MISSING");
    assert!(control.text().contains("start or control relays"));
    assert!(control.action().unwrap().contains("relay control"));

    let pause = Reason::feature_missing("relay_pause");
    assert!(pause.text().contains("pause a running relay"));
    assert!(pause.action().unwrap().contains("stop the relay"));
}

#[test]
fn unknown_feature_falls_back_to_generic_text_and_action() {
    let reason = Reason::feature_missing("not_a_known_feature");
    assert_eq!(reason.code(), "FEATURE_MISSING");
    assert_eq!(reason.text(), "Hive is missing an optional feature");
    assert!(reason.action().unwrap().contains("Feature unavailable"));
}

/// Every refusal of a role names the role, and none sends the contributor
/// to a setting only the hive's owner can change without saying to ask.
#[test]
fn a_refused_role_names_the_role_and_who_can_fix_it() {
    for why in [
        RoleRefusal::NotAllowed,
        RoleRefusal::NoGrant,
        RoleRefusal::RunnerCap,
        RoleRefusal::TrustTooLow,
        RoleRefusal::UnknownRole,
    ] {
        let reason = Reason::role_refused("reviewer", why);
        let action = reason.action().unwrap();
        assert!(action.contains("\"reviewer\""), "{why:?}: {action}");
        assert!(action.contains("owner"), "{why:?}: {action}");
    }
}

#[test]
fn lending_paused_after_restart_names_the_button_that_resumes_it() {
    // The Status page's button, by its name. The sentence is on the Choose a
    // hive page and in a notification too, so it names the page.
    assert_eq!(
        Reason::lending_paused_after_restart().action(),
        Some("Choose Start again on the Status page"),
    );
}

#[test]
fn an_available_update_names_where_to_download_it() {
    // The same words the window shows, as a notification has no link: where
    // a newer Forager comes from is this repository's releases page.
    assert_eq!(
        Reason::update_available().action(),
        Some("Download it from Forager's releases page and install it over this one"),
    );
}

#[test]
fn a_restart_says_whether_one_relay_or_several_have_not_started_again() {
    let several = ["bees".to_string(), "docs".to_string()];
    for (reason, text, action) in [
        (
            Reason::lending_paused_after_restart(),
            "Your relay has not started again",
            "Choose Start again on the Status page",
        ),
        (
            Reason::lending_paused_for(&several[1..]),
            "Your relay has not started again",
            "Start again on the Status page starts docs",
        ),
        (
            Reason::lending_paused_for(&several),
            "Your relays have not started again",
            "Start again on the Status page starts bees and docs",
        ),
    ] {
        assert_eq!((reason.text().as_ref(), reason.action()), (text, Some(action)));
        assert_eq!(reason.code(), "LENDING_PAUSED_AFTER_RESTART");
    }
    // A state an older service sent has no `several`.
    let old = r#"{"LendingPausedAfterRestart":{"action":"Choose Start again on the Status page"}}"#;
    assert_eq!(serde_json::from_str::<Reason>(old).unwrap(), Reason::lending_paused_after_restart());
}
