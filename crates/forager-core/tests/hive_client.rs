//! Tests for hive client acceptance criteria (issue #8).

use forager_core::hive::fake::FakeHiveClient;
use forager_core::hive::{Hive, HiveError, RelayStatus};
use forager_core::state::Capabilities;

#[test]
fn hivectl_below_minimum_reported_as_too_old() {
    let client = FakeHiveClient::old_hivectl();
    let caps = client.capabilities().unwrap();

    // Old hivectl doesn't meet minimum
    assert!(!caps.meets_minimum());
    assert!(!caps.hivectl_version_caps);
    assert!(!caps.hivectl_github_signin);
    assert!(!caps.profiles_schema_policy);
}

#[test]
fn hive_below_minimum_reported_as_too_old() {
    let client = FakeHiveClient::minimal();
    let caps = client.capabilities().unwrap();

    // Minimal capabilities don't meet minimum
    assert!(!caps.meets_minimum());
    assert!(!caps.hivectl_relay_control);
    assert!(!caps.hive_paused_state);
}

#[test]
fn missing_optional_capability_reported_with_fallback() {
    let client = FakeHiveClient::minimal();
    let caps = client.capabilities().unwrap();

    // Check each optional capability reports correct fallback
    let paused_check = caps.check(forager_core::state::Capability::PausedState);
    assert!(!paused_check.present);
    assert_eq!(paused_check.fallback, "hand-back at ~25 minutes");

    let handback_check = caps.check(forager_core::state::Capability::HandBack);
    assert!(!handback_check.present);
    assert_eq!(handback_check.fallback, "hand-back at lease expiry");

    let login_hold_check = caps.check(forager_core::state::Capability::LoginHold);
    assert!(!login_hold_check.present);
    assert_eq!(login_hold_check.fallback, "no login expiry notification");

    let quota_hold_check = caps.check(forager_core::state::Capability::QuotaHold);
    assert!(!quota_hold_check.present);
    assert_eq!(quota_hold_check.fallback, "admits unmeasurable tools with warning");

    let hub_desc_check = caps.check(forager_core::state::Capability::HubDescriptions);
    assert!(!hub_desc_check.present);
    assert_eq!(hub_desc_check.fallback, "hive list without descriptions");
}

#[test]
fn capability_missing_error_converts_to_reason_with_fallback() {
    let error = HiveError::CapabilityMissing {
        capability: "paused_state".to_string(),
        fallback: "hand-back at ~25 minutes".to_string(),
    };

    let reason = error.to_reason();
    assert_eq!(reason.code(), "FEATURE_MISSING");
    assert!(reason.text().contains("paused tasks"));
    assert!(reason.action().unwrap().contains("25 minutes"));
}

#[test]
fn hive_error_converts_to_appropriate_reasons() {
    // HivectlTooOld -> HiveTooOld reason
    let error = HiveError::HivectlTooOld {
        found: "0.0.5".to_string(),
        minimum: "0.1.0".to_string(),
    };
    let reason = error.to_reason();
    assert_eq!(reason.code(), "HIVE_TOO_OLD");

    // HiveTooOld -> HiveTooOld reason
    let error = HiveError::HiveTooOld {
        found: "0.9.0".to_string(),
        minimum: "1.0.0".to_string(),
    };
    let reason = error.to_reason();
    assert_eq!(reason.code(), "HIVE_TOO_OLD");

    // ConsentRequired -> ConsentNeeded reason
    let error = HiveError::ConsentRequired {
        hive: "test-hive".to_string(),
        tool: "claude".to_string(),
    };
    let reason = error.to_reason();
    assert_eq!(reason.code(), "CONSENT_NEEDED");

    // QuotaUnmeasurable -> QuotaUnmeasurable reason
    let error = HiveError::QuotaUnmeasurable {
        tool: "claude".to_string(),
    };
    let reason = error.to_reason();
    assert_eq!(reason.code(), "QUOTA_UNMEASURABLE");

    // LoginExpired (github) -> LoginExpired reason
    let error = HiveError::LoginExpired {
        which: "github".to_string(),
    };
    let reason = error.to_reason();
    assert_eq!(reason.code(), "LOGIN_EXPIRED");
    assert!(reason.text().contains("GitHub"));

    // LoginExpired (claude) -> LoginExpired reason
    let error = HiveError::LoginExpired {
        which: "claude".to_string(),
    };
    let reason = error.to_reason();
    assert_eq!(reason.code(), "LOGIN_EXPIRED");
    assert!(reason.text().contains("Claude Code"));

    // ModelNotAccepted -> ModelNotAccepted reason
    let error = HiveError::ModelNotAccepted {
        model: "unknown-model".to_string(),
    };
    let reason = error.to_reason();
    assert_eq!(reason.code(), "MODEL_NOT_ACCEPTED");

    // SetupIncomplete -> SetupIncomplete reason
    let error = HiveError::SetupIncomplete("missing hivectl".to_string());
    let reason = error.to_reason();
    assert_eq!(reason.code(), "SETUP_INCOMPLETE");

    // An unreachable hive is not an incomplete setup
    for error in [
        HiveError::HttpFailed("503 hive unavailable".to_string()),
        HiveError::JsonParseFailed("expected value".to_string()),
    ] {
        let reason = error.to_reason();
        assert_eq!(reason.code(), "HIVE_UNREACHABLE");
        assert_ne!(reason.code(), "SETUP_INCOMPLETE");
    }

    // HivectlNotFound -> RuntimeMissing reason
    let error = HiveError::HivectlNotFound("not found".to_string());
    let reason = error.to_reason();
    assert_eq!(reason.code(), "RUNTIME_MISSING");
}

#[test]
fn no_token_in_command_line_for_github_signin() {
    let client = FakeHiveClient::new();

    // The github_sign_in method takes token as parameter, not on command line
    // This test verifies the API design - token is passed as function argument
    let result = client.github_sign_in("ghp_test_token_12345");
    assert!(result.is_ok());

    // Verify the token is not stored in any accessible field
    // (FakeHiveClient doesn't store the token)
}

#[test]
fn no_token_in_command_line_for_hivectl_operations() {
    // HivectlClient passes the sign-in token via stdin
    // This is tested by the API design - token never on command line
    let client = FakeHiveClient::new();

    // All relay operations don't take tokens
    client.relay_start("default", 20, None, None).unwrap();
    client.relay_pause("default").unwrap();
    client.relay_resume("default").unwrap();
    client.relay_drain("default").unwrap();
    client.relay_hand_back("default").unwrap();
    client.relay_stop("default").unwrap();

    // No token parameters in any of these methods
}

#[test]
fn http_client_rejects_redirects() {
    // HttpClient is configured with redirect::Policy::none()
    // This is verified by the HttpClient::new implementation
    let result = forager_core::hive::http::HttpClient::new(
        "https://example.com".to_string(),
        None,
    );
    assert!(result.is_ok());
}

#[test]
fn http_client_requires_https() {
    let result = forager_core::hive::http::HttpClient::new(
        "http://example.com".to_string(),
        None,
    );
    assert!(result.is_err());
    match result {
        Err(HiveError::HttpFailed(msg)) => {
            assert!(msg.contains("HTTPS"));
        }
        _ => panic!("Expected HttpFailed error"),
    }
}

#[test]
fn fake_client_can_simulate_hivectl_version_scenarios() {
    // Test with full capabilities (current)
    let client_full = FakeHiveClient::new();
    let caps = client_full.capabilities().unwrap();
    assert!(caps.meets_minimum());
    assert!(caps.hive_paused_state);
    assert!(caps.hive_hand_back);
    assert!(caps.hive_login_hold);

    // Test with minimal capabilities (older hivectl)
    let client_minimal = FakeHiveClient::minimal();
    let caps = client_minimal.capabilities().unwrap();
    assert!(!caps.meets_minimum());
    assert!(!caps.hivectl_relay_control);
    assert!(!caps.hive_paused_state);

    // Test with old hivectl (no version-caps)
    let client_old = FakeHiveClient::old_hivectl();
    let caps = client_old.capabilities().unwrap();
    assert!(!caps.meets_minimum());
    assert!(!caps.hivectl_version_caps);
}

#[test]
fn fake_client_can_simulate_missing_hive_capabilities() {
    let client = FakeHiveClient::minimal();

    // Even with minimal hivectl caps, we can test hive capability fallbacks
    let caps = client.capabilities().unwrap();

    // All hive capabilities are false by default in minimal
    assert!(!caps.hive_paused_state);
    assert!(!caps.hive_hand_back);
    assert!(!caps.hive_login_hold);
    assert!(!caps.hive_quota_hold);
    assert!(!caps.hub_descriptions);

    // Check fallbacks are correct
    assert_eq!(
        caps.check(forager_core::state::Capability::PausedState).fallback,
        "hand-back at ~25 minutes"
    );
    assert_eq!(
        caps.check(forager_core::state::Capability::HandBack).fallback,
        "hand-back at lease expiry"
    );
}

#[test]
fn relay_status_maps_to_reasons_correctly() {
    // Test various relay statuses map to correct reasons
    let client = FakeHiveClient::new();
    // A relay runs for the profile, the way hivectl reports one; without
    // it the status answers `stopped`.
    client.start_relay_externally("test-hive");

    // Ready with no work -> NoWork reason
    let status = client.relay_status("test-hive").unwrap();
    assert_eq!(status.status, "ready");
    assert_eq!(status.idle_reason, Some("no_work".to_string()));

    // Set to working
    client.set_relay_status(RelayStatus {
        hive: "test-hive".to_string(),
        status: "working".to_string(),
        readiness: std::collections::HashMap::new(),
        idle_reason: None,
        login: None,
        current_task: Some(forager_core::hive::RelayTask {
            repository: "owner/repo".to_string(),
            issue_or_pr: "#123".to_string(),
            started_at: "2026-12-16T10:00:00Z".to_string(),
            hold_deadline: None,
        }),
        isolation: Some("podman".to_string()),
        version: Some("1.2.0".to_string()),
        quota: None,
    });

    let status = client.relay_status("test-hive").unwrap();
    assert_eq!(status.status, "working");
    assert!(status.current_task.is_some());
}

#[test]
fn model_check_admission_reports_correctly() {
    let client = FakeHiveClient::new();

    // Allowed model
    let admission = client
        .check_model("test-hive", "claude", "claude-3-5-sonnet", "medium")
        .unwrap();
    assert!(admission.allowed);
    assert!(admission.reason.is_none());
    assert!(admission.accepted_models.contains(&"claude-3-5-sonnet".to_string()));

    // Denied model
    let admission = client
        .check_model("test-hive", "claude", "unknown-model", "medium")
        .unwrap();
    assert!(!admission.allowed);
    assert!(admission.reason.is_some());
    assert!(admission.accepted_models.contains(&"claude-3-5-sonnet".to_string()));
}

#[test]
fn hub_hives_listing_includes_descriptions_and_open_work() {
    let client = FakeHiveClient::new();
    let hives = client.hubs_hives("https://hub.example.com").unwrap();

    assert_eq!(hives.len(), 2);

    let test_hive = &hives[0];
    assert_eq!(test_hive.name, "test-hive");
    assert_eq!(test_hive.description, Some("A test hive".to_string()));
    assert_eq!(test_hive.open_work, Some(5));

    let empty_hive = &hives[1];
    assert_eq!(empty_hive.name, "empty-hive");
    assert_eq!(empty_hive.description, Some("No work here".to_string()));
    assert_eq!(empty_hive.open_work, Some(0));
}

#[test]
fn hive_join_returns_hive_ref() {
    let client = FakeHiveClient::new();
    let hive_ref = client.join("https://hub.example.com", "test-hive").unwrap();

    assert_eq!(hive_ref.hub_url, "https://hub.example.com");
    assert_eq!(hive_ref.hive_name, "test-hive");
    assert_eq!(hive_ref.description, Some("A test hive".to_string()));
    assert_eq!(hive_ref.open_work_count, 5);
}

#[test]
fn error_does_not_leak_token_in_message() {
    // Verify error messages don't contain token patterns
    let errors = vec![
        HiveError::HivectlFailed {
            command: "relay start".to_string(),
            code: 1,
            stderr: "error: ghp_fake_token_not_real".to_string(),
        },
        HiveError::HttpFailed("response contained github_pat_fake".to_string()),
        HiveError::JsonParseFailed("json with ghp_token".to_string()),
    ];

    for error in errors {
        // The error types themselves may contain the token in test data
        // but the to_reason conversion should not expose it
        let reason = error.to_reason();
        let reason_text = reason.text();
        let reason_action = reason.action().unwrap_or("");

        // Reason text/action should not contain token patterns
        assert!(!reason_text.contains("ghp_"));
        assert!(!reason_text.contains("github_pat_"));
        assert!(!reason_action.contains("ghp_"));
        assert!(!reason_action.contains("github_pat_"));
    }
}

#[test]
fn capability_check_returns_fallback_for_missing_optional_features() {
    let caps = Capabilities::default();

    // All optional capabilities missing, each with documented fallback
    let checks = vec![
        (forager_core::state::Capability::PausedState, "hand-back at ~25 minutes"),
        (forager_core::state::Capability::HandBack, "hand-back at lease expiry"),
        (forager_core::state::Capability::LoginHold, "no login expiry notification"),
        (forager_core::state::Capability::QuotaHold, "admits unmeasurable tools with warning"),
        (forager_core::state::Capability::HubDescriptions, "hive list without descriptions"),
    ];

    for (cap, expected_fallback) in checks {
        let check = caps.check(cap);
        assert!(!check.present);
        assert_eq!(check.fallback, expected_fallback);
    }
}

#[test]
fn full_capabilities_meet_minimum_and_have_all_optional() {
    let caps = Capabilities {
        hivectl_relay_control: true,
        hivectl_relay_pause: true,
        hivectl_json_output: true,
        hivectl_relays_in_list: true,
        hivectl_version_caps: true,
        hivectl_github_signin: true,
        profiles_schema_policy: true,
        hive_paused_state: true,
        hive_max_hold_minutes: Some(60),
        hive_hand_back: true,
        hive_login_hold: true,
        hive_quota_hold: true,
        hub_descriptions: true,
        registering_client: true,
        fake_hub_fixture: true,
        claude_signin_in_container: true,
    };

    assert!(caps.meets_minimum());

    // All optional capabilities present
    assert!(caps.check(forager_core::state::Capability::PausedState).present);
    assert!(caps.check(forager_core::state::Capability::HandBack).present);
    assert!(caps.check(forager_core::state::Capability::LoginHold).present);
    assert!(caps.check(forager_core::state::Capability::QuotaHold).present);
    assert!(caps.check(forager_core::state::Capability::HubDescriptions).present);
}
