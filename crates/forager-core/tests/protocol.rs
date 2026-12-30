//! Tests for the local protocol.

use forager_core::protocol::{
    Command, CommandExt, Event, EventExt, MIN_PROTOCOL_VERSION, PROTOCOL_VERSION,
    versions_compatible,
};
use forager_core::state::{
    Capabilities, CheckResult, ForagerState, Mode, SetupChecks, SetupPrerequisites,
};

fn minimal_state() -> ForagerState {
    ForagerState {
        tool_keys: Default::default(),
        tool_addresses: Default::default(),
        relay_tools: Default::default(),
        protocol: PROTOCOL_VERSION,
        mode: Mode::Idle,
        hive: None,
        relay: None,
        task: None,
        reason: None,
        quota: None,
        update_available: None,
        known_bad: None,
        relay_role: None,
        consent_given_at: None,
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
        hold_deadline: None,
        hive_tool: None,
        hive_tools: Default::default(),
        defaults: None,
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
    }
}

#[test]
fn command_hello_serialization() {
    let cmd = Command::Hello {
        version: PROTOCOL_VERSION,
        token: "test-token-123".to_string(),
    };
    let line = cmd.to_line().unwrap();
    assert!(line.starts_with("{\"type\":\"Hello\""));
    assert!(line.contains("\"version\":2"));
    assert!(line.contains("\"token\":\"test-token-123\""));
    assert!(line.ends_with("\n"));

    let parsed = Command::from_line(&line).unwrap();
    assert_eq!(cmd, parsed);
}

#[test]
fn command_pause_serialization() {
    let cmd = Command::Pause { relay: None };
    let line = cmd.to_line().unwrap();
    assert_eq!(line, "{\"type\":\"Pause\"}\n");

    let parsed = Command::from_line(&line).unwrap();
    assert_eq!(cmd, parsed);
}

#[test]
fn command_resume_serialization() {
    let cmd = Command::Resume { relay: None };
    let line = cmd.to_line().unwrap();
    assert_eq!(line, "{\"type\":\"Resume\"}\n");
}

#[test]
fn command_no_new_tasks_serialization() {
    let cmd = Command::NoNewTasks { relay: None };
    let line = cmd.to_line().unwrap();
    assert_eq!(line, "{\"type\":\"NoNewTasks\"}\n");
}

#[test]
fn command_quit_serialization() {
    let cmd = Command::Quit { finish_first: true, relay: None };
    let line = cmd.to_line().unwrap();
    assert!(line.contains("\"type\":\"Quit\""));
    assert!(line.contains("\"finish_first\":true"));
    assert!(line.ends_with("\n"));

    let cmd2 = Command::Quit { finish_first: false, relay: None };
    let line2 = cmd2.to_line().unwrap();
    assert!(line2.contains("\"finish_first\":false"));
}

#[test]
fn command_join_hive_serialization() {
    let cmd = Command::JoinHive {
        hub: "https://hub.example.com".to_string(),
        address: None,
        hive: "my-hive".to_string(),
    };
    let line = cmd.to_line().unwrap();
    assert!(line.contains("\"type\":\"JoinHive\""));
    assert!(line.contains("hub.example.com"));
    assert!(line.contains("my-hive"));
}

#[test]
fn command_set_reserve_serialization() {
    let cmd = Command::SetReserve { percent: 20 };
    let line = cmd.to_line().unwrap();
    assert!(line.contains("\"type\":\"SetReserve\""));
    assert!(line.contains("\"percent\":20"));
}

#[test]
fn command_give_consent_serialization() {
    let cmd = Command::GiveConsent { statement: 1 };
    let line = cmd.to_line().unwrap();
    assert!(line.contains("\"type\":\"GiveConsent\""));
    assert!(line.contains("\"statement\":1"));
}

#[test]
fn command_start_signin_serialization() {
    let cmd = Command::StartSignIn {
        which: forager_core::protocol::SignInType::Github,
    };
    let line = cmd.to_line().unwrap();
    assert!(line.contains("\"type\":\"StartSignIn\""));
    assert!(line.contains("\"which\":\"github\""));

    let cmd2 = Command::StartSignIn {
        which: forager_core::protocol::SignInType::Claude,
    };
    let line2 = cmd2.to_line().unwrap();
    assert!(line2.contains("\"which\":\"claude\""));
}

#[test]
fn event_state_serialization() {
    let evt = Event::State(minimal_state());
    let line = evt.to_line().unwrap();
    assert!(line.starts_with("{\"type\":\"State\""));
    assert!(line.contains("\"protocol\":2"));
    assert!(line.contains("\"mode\":\"Idle\""));
    assert!(line.ends_with("\n"));

    let parsed = Event::from_line(&line).unwrap();
    assert_eq!(evt, parsed);
}

#[test]
fn event_notice_serialization() {
    let evt = Event::Notice {
        reason: "Task handed back to hive".to_string(),
    };
    let line = evt.to_line().unwrap();
    assert!(line.contains("\"type\":\"Notice\""));
    assert!(line.contains("Task handed back"));
    assert!(line.ends_with("\n"));
}

#[test]
fn event_error_serialization() {
    let evt = Event::Error {
        code: "SETUP_INCOMPLETE".to_string(),
        text: "Container runtime not found".to_string(),
    };
    let line = evt.to_line().unwrap();
    assert!(line.contains("\"type\":\"Error\""));
    assert!(line.contains("SETUP_INCOMPLETE"));
    assert!(line.contains("Container runtime"));
}

#[test]
fn event_version_mismatch_serialization() {
    let evt = Event::VersionMismatch {
        min_version: 1,
        max_version: 2,
    };
    let line = evt.to_line().unwrap();
    assert!(line.contains("\"type\":\"VersionMismatch\""));
    assert!(line.contains("\"min_version\":1"));
    assert!(line.contains("\"max_version\":2"));
}

#[test]
fn version_compatibility_same_version() {
    assert!(versions_compatible(2, 2));
}

#[test]
fn version_compatibility_client_older() {
    assert!(versions_compatible(2, 3));
    assert!(versions_compatible(2, 4));
}

#[test]
fn version_compatibility_client_newer_fails() {
    assert!(!versions_compatible(4, 3));
    assert!(!versions_compatible(3, 2));
}

#[test]
fn version_compatibility_below_minimum_fails() {
    assert!(!versions_compatible(1, 2));
    assert!(!versions_compatible(0, 2));
}

#[test]
fn protocol_constants() {
    assert_eq!(PROTOCOL_VERSION, 2);
    assert_eq!(MIN_PROTOCOL_VERSION, 2);
}

#[test]
fn version_mismatch_event_creation() {
    let evt = forager_core::protocol::version_mismatch_event(1);
    match evt {
        Event::VersionMismatch { min_version, max_version } => {
            assert_eq!(min_version, 2);
            assert_eq!(max_version, 2);
        }
        _ => panic!("Expected VersionMismatch event"),
    }
}

#[test]
fn roundtrip_all_commands() {
    let commands = vec![
        Command::Hello { version: 1, token: "token".to_string() },
        Command::Start { relay: None },
        Command::Start { relay: Some("bees-review".to_string()) },
        Command::AllowNewTasks { relay: None },
        Command::AddRelay {
            name: "bees-review".to_string(),
            role: Some("reviewer".to_string()),
            model: "claude-opus-5-5".to_string(),
            effort: "high".to_string(),
            tool: Some("claude".to_string()),
        },
        Command::RemoveRelay { name: "bees-review".to_string() },
        Command::SetRole { role: Some("reviewer".to_string()), relay: None },
        Command::SetRole { role: None, relay: Some("bees-review".to_string()) },
        Command::Pause { relay: None },
        Command::Resume { relay: None },
        Command::NoNewTasks { relay: None },
        Command::Quit { finish_first: true, relay: None },
        Command::Quit { finish_first: false, relay: None },
        Command::JoinHive { hub: "https://h".to_string(), address: None, hive: "h".to_string() },
        Command::SetReserve { percent: 10 },
        Command::GiveConsent { statement: 1 },
        Command::StartSignIn { which: forager_core::protocol::SignInType::Github },
        Command::StartSignIn { which: forager_core::protocol::SignInType::Claude },
    ];

    for cmd in commands {
        let line = cmd.to_line().unwrap();
        let parsed = Command::from_line(&line).unwrap();
        assert_eq!(cmd, parsed, "Roundtrip failed for {:?}", cmd);
    }
}

#[test]
fn roundtrip_all_events() {
    let events = vec![
        Event::State(minimal_state()),
        Event::Reply(minimal_state()),
        Event::Notice { reason: "notice".to_string() },
        Event::Error { code: "CODE".to_string(), text: "text".to_string() },
        Event::VersionMismatch { min_version: 1, max_version: 2 },
    ];

    for evt in events {
        let line = evt.to_line().unwrap();
        let parsed = Event::from_line(&line).unwrap();
        assert_eq!(evt, parsed, "Roundtrip failed for {:?}", evt);
    }
}

#[test]
fn newline_delimited_format() {
    // Each message must end with exactly one newline
    let cmd = Command::Pause { relay: None };
    let line = cmd.to_line().unwrap();
    assert_eq!(line.matches('\n').count(), 1);
    assert!(line.ends_with('\n'));
    assert!(!line.ends_with("\n\n"));

    let evt = Event::Notice { reason: "test".to_string() };
    let line = evt.to_line().unwrap();
    assert_eq!(line.matches('\n').count(), 1);
    assert!(line.ends_with('\n'));
}

#[test]
fn exit_and_exiting_keep_their_wire_shape() {
    let cmd = Command::from_line(r#"{"type":"Exit","finish_first":true}"#).unwrap();
    assert_eq!(
        cmd,
        Command::Exit {
            finish_first: true,
            anyway: false
        }
    );
    assert_eq!(
        cmd.to_line().unwrap(),
        "{\"type\":\"Exit\",\"finish_first\":true,\"anyway\":false}\n"
    );
    assert_eq!(Event::Exiting.to_line().unwrap(), "{\"type\":\"Exiting\"}\n");
}
