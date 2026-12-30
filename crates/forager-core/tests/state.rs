//! Tests for state structures.

use forager_core::state::{
    Capabilities, Capability, CheckResult, HiveRef, Mode, QuotaView, RelayStatus, RelayView,
    SetupChecks, SetupPrerequisites, TaskView,
};

#[test]
fn mode_serialization() {
    let modes = vec![
        Mode::Working,
        Mode::Paused,
        Mode::Draining,
        Mode::Idle,
        Mode::NeedsAttention,
    ];

    for mode in modes {
        let json = serde_json::to_string(&mode).unwrap();
        let parsed: Mode = serde_json::from_str(&json).unwrap();
        assert_eq!(mode, parsed);
    }
}

#[test]
fn check_result_serialization() {
    let ok = CheckResult::Ok;
    let json = serde_json::to_string(&ok).unwrap();
    assert_eq!(json, "\"Ok\"");
    let parsed: CheckResult = serde_json::from_str(&json).unwrap();
    assert_eq!(ok, parsed);

    let missing = CheckResult::Missing { fix: "Install podman".to_string() };
    let json = serde_json::to_string(&missing).unwrap();
    assert!(json.contains("Missing"));
    assert!(json.contains("Install podman"));
    let parsed: CheckResult = serde_json::from_str(&json).unwrap();
    assert_eq!(missing, parsed);
}

#[test]
fn setup_checks_all_fields() {
    let setup = SetupChecks {
        prerequisites: SetupPrerequisites {
            container_runtime: CheckResult::Ok,
            hivectl: CheckResult::Missing {
                fix: "Install hivectl".to_string(),
            },
            github_signin: CheckResult::Ok,
            claude_signin: CheckResult::Missing {
                fix: "Run claude auth login".to_string(),
            },
        },
        consent: CheckResult::Ok,
    };

    let json = serde_json::to_value(&setup).unwrap();
    assert_eq!(
        json,
        serde_json::json!({
            "container_runtime": "Ok",
            "hivectl": { "Missing": { "fix": "Install hivectl" } },
            "github_signin": "Ok",
            "claude_signin": { "Missing": { "fix": "Run claude auth login" } },
            "consent": "Ok",
        })
    );
    let parsed: SetupChecks = serde_json::from_value(json).unwrap();
    assert_eq!(setup, parsed);
}

#[test]
fn capabilities_defaults_false() {
    let caps = Capabilities::default();
    assert!(!caps.hivectl_relay_control);
    assert!(!caps.hivectl_json_output);
    assert!(!caps.hivectl_relays_in_list);
    assert!(!caps.hivectl_version_caps);
    assert!(!caps.hive_paused_state);
    assert_eq!(caps.hive_max_hold_minutes, None);
    assert!(!caps.hive_hand_back);
    assert!(!caps.hive_login_hold);
    assert!(!caps.hive_quota_hold);
    assert!(!caps.hivectl_github_signin);
    assert!(!caps.profiles_schema_policy);
    assert!(!caps.hub_descriptions);
    assert!(!caps.registering_client);
    assert!(!caps.fake_hub_fixture);
    assert!(!caps.claude_signin_in_container);
}

#[test]
fn capabilities_meets_minimum() {
    let mut caps = Capabilities::default();
    assert!(!caps.meets_minimum());

    // Set all minimum required
    caps.hivectl_relay_control = true;
    caps.hivectl_json_output = true;
    caps.hivectl_version_caps = true;
    caps.hivectl_github_signin = true;
    caps.profiles_schema_policy = true;
    assert!(caps.meets_minimum());
}

#[test]
fn capability_check_present() {
    let mut caps = Capabilities::default();
    caps.hive_paused_state = true;
    caps.hive_max_hold_minutes = Some(60);

    let check = caps.check(Capability::PausedState);
    assert!(check.present);
    assert_eq!(check.fallback, "hand-back at ~25 minutes");
}

#[test]
fn capability_check_missing_with_fallback() {
    let caps = Capabilities::default();

    let check = caps.check(Capability::PausedState);
    assert!(!check.present);
    assert_eq!(check.fallback, "hand-back at ~25 minutes");

    let check = caps.check(Capability::HandBack);
    assert!(!check.present);
    assert_eq!(check.fallback, "hand-back at lease expiry");

    let check = caps.check(Capability::LoginHold);
    assert!(!check.present);
    assert_eq!(check.fallback, "no login expiry notification");

    let check = caps.check(Capability::QuotaHold);
    assert!(!check.present);
    assert_eq!(check.fallback, "admits unmeasurable tools with warning");

    let check = caps.check(Capability::HubDescriptions);
    assert!(!check.present);
    assert_eq!(check.fallback, "hive list without descriptions");
}

#[test]
fn relay_status_serialization() {
    let statuses = vec![
        RelayStatus::Starting,
        RelayStatus::Ready,
        RelayStatus::Working,
        RelayStatus::Paused,
        RelayStatus::Draining,
        RelayStatus::Stopped,
        RelayStatus::Error("connection failed".to_string()),
    ];

    for status in statuses {
        let json = serde_json::to_string(&status).unwrap();
        let parsed: RelayStatus = serde_json::from_str(&json).unwrap();
        assert_eq!(status, parsed);
    }
}

#[test]
fn hive_ref_serialization() {
    let hive = HiveRef {
        hub_url: "https://hub.example.com".to_string(),
        hive_name: "my-hive".to_string(),
        description: Some("A test hive".to_string()),
        open_work_count: 5,
    };

    let json = serde_json::to_string(&hive).unwrap();
    let parsed: HiveRef = serde_json::from_str(&json).unwrap();
    assert_eq!(hive, parsed);
}

#[test]
fn quota_view_serialization() {
    let quota = QuotaView {
        tool: "claude".to_string(),
        percent_remaining: 75,
        reserve_percent: 20,
        window_reset_seconds: Some(3600),
    };

    let json = serde_json::to_string(&quota).unwrap();
    let parsed: QuotaView = serde_json::from_str(&json).unwrap();
    assert_eq!(quota, parsed);
}

#[test]
fn relay_view_serialization() {
    let relay = RelayView {
        hive_name: "my-hive".to_string(),
        status: RelayStatus::Ready,
        isolation: "podman".to_string(),
        version: "1.2.3".to_string(),
        role: None,
        model: None,
        tasks: None,
        beside: Vec::new(),
    };

    let json = serde_json::to_string(&relay).unwrap();
    let parsed: RelayView = serde_json::from_str(&json).unwrap();
    assert_eq!(relay, parsed);
}

#[test]
fn task_view_serialization() {
    let task = TaskView {
        repository: "owner/repo".to_string(),
        issue_or_pr: "#123".to_string(),
        elapsed_seconds: 300,
        progress: Some("Analyzing code".to_string()),
    };

    let json = serde_json::to_string(&task).unwrap();
    let parsed: TaskView = serde_json::from_str(&json).unwrap();
    assert_eq!(task, parsed);
}

#[test]
fn forager_state_serialization() {
    use forager_core::state::ForagerState;

    let state = ForagerState {
        consent_given_at: None,
        protocol: 1,
        mode: Mode::Working,
        hive: Some(HiveRef {
            hub_url: "https://hub.example.com".to_string(),
            hive_name: "my-hive".to_string(),
            description: None,
            open_work_count: 3,
        }),
        relay: Some(RelayView {
            hive_name: "my-hive".to_string(),
            status: RelayStatus::Working,
            isolation: "podman".to_string(),
            version: "1.0.0".to_string(),
            role: None,
            model: None,
            tasks: None,
            beside: Vec::new(),
        }),
        task: Some(TaskView {
            repository: "owner/repo".to_string(),
            issue_or_pr: "#456".to_string(),
            elapsed_seconds: 120,
            progress: Some("Writing tests".to_string()),
        }),
        reason: None,
        quota: Some(QuotaView {
            tool: "claude".to_string(),
            percent_remaining: 80,
            reserve_percent: 20,
            window_reset_seconds: Some(7200),
        }),
        update_available: None,
        known_bad: None,
        relay_role: None,
        relay_model: None,
        tool: "claude".into(),
        quota_reserve_percent: None,
        task_limit: None,
        openrouter_credit: None,
        skin: None,
        update_check_failing: false,
        update_check_last_ok: None,
        relays: Vec::new(),
        http_unaccepted: false,
        http_accepted: Default::default(),
        after_task: None,
        starting: None,
        relay_roles: Default::default(),
        ended: Default::default(),
        relay_limits: Default::default(),
        started_limits: Default::default(),
        relay_copies: Default::default(),
        copies_short: Default::default(),
        not_started_again: Vec::new(),
        default_model: Default::default(),
        hive_model: Default::default(),
        default_limits: Default::default(),
        hive_limits: Default::default(),
        hive_tool: None,
        hive_tools: Default::default(),
        defaults: None,
        tool_keys: Default::default(),
        tool_addresses: Default::default(),
        relay_tools: Default::default(),
        hold_deadline: None,
        setup: SetupChecks {
            prerequisites: SetupPrerequisites {
                container_runtime: CheckResult::Ok,
                hivectl: CheckResult::Ok,
                github_signin: CheckResult::Ok,
                claude_signin: CheckResult::Ok,
            },
            consent: CheckResult::Ok,
        },
        capabilities: Capabilities::default(),
    };

    let json = serde_json::to_string(&state).unwrap();
    let parsed: ForagerState = serde_json::from_str(&json).unwrap();
    // hold_deadline is skipped in serialization
    assert_eq!(state.protocol, parsed.protocol);
    assert_eq!(state.mode, parsed.mode);
    assert_eq!(state.hive, parsed.hive);
    assert_eq!(state.relay, parsed.relay);
    assert_eq!(state.task, parsed.task);
    assert_eq!(state.quota, parsed.quota);
}

#[test]
fn a_state_without_update_check_failing_still_reads() {
    use forager_core::service::state_machine::ServiceStateMachine;
    use forager_core::state::ForagerState;

    // A service built before the field existed does not send it.
    let mut json = serde_json::to_value(ServiceStateMachine::initial_state()).unwrap();
    assert_eq!(
        json.as_object_mut().unwrap().remove("update_check_failing"),
        Some(serde_json::Value::Bool(false))
    );
    let parsed: ForagerState = serde_json::from_value(json).unwrap();
    assert!(!parsed.update_check_failing);
}

#[test]
fn a_state_without_update_check_last_ok_still_reads() {
    use forager_core::service::state_machine::ServiceStateMachine;
    use forager_core::state::ForagerState;

    // A service built before the field existed does not send it: no check
    // ever got an answer as far as it knows.
    let mut json = serde_json::to_value(ServiceStateMachine::initial_state()).unwrap();
    assert_eq!(
        json.as_object_mut().unwrap().remove("update_check_last_ok"),
        None
    );
    let parsed: ForagerState = serde_json::from_value(json).unwrap();
    assert_eq!(parsed.update_check_last_ok, None);
}
