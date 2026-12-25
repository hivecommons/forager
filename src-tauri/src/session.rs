//! Nothing here works yet.

use crate::core::state::{ForagerState, RelayView};

fn may_call(_label: &str, _command: &str) -> bool {
    false
}

fn label(_relay: &str) -> String {
    String::new()
}

fn running<'a>(_state: &'a ForagerState, _name: &str) -> Option<&'a RelayView> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::service::state_machine::ServiceStateMachine;

    #[test]
    fn a_session_window_may_only_look_and_no_other_window_may() {
        for window in ["session-bees", "session-bees:2"] {
            assert!(may_call(window, "session_view"), "{window}");
            for command in ["quit_forager", "start_contributing", "get_state", "open_session", ""] {
                assert!(!may_call(window, command), "{window}: {command}");
            }
        }
        for window in ["main", "help", "permissions"] {
            assert!(may_call(window, "quit_forager"), "{window}");
            assert!(!may_call(window, "session_view"), "{window}");
        }
    }

    #[test]
    fn a_session_window_has_no_permission_for_tauri_or_its_plugins() {
        let read = |text: &str| serde_json::from_str::<serde_json::Value>(text).unwrap();
        let session = read(include_str!("../capabilities/session.json"));
        assert_eq!(session["windows"], serde_json::json!(["session-*"]));
        assert_eq!(session["permissions"], serde_json::json!([]));
        let default = read(include_str!("../capabilities/default.json"));
        assert_eq!(default["windows"], serde_json::json!(["main"]));
    }

    #[test]
    fn each_relay_has_one_window() {
        assert_eq!(label("Bees"), "session-bees");
        assert_eq!(label("bees.2"), "session-bees:2");
        assert_ne!(label("bees.2"), label("bees-2"));
    }

    #[test]
    fn only_a_running_relay_has_a_session() {
        let relay = |status: &str, isolation: &str| {
            serde_json::json!({
                "hive_name": "https://bees.example", "status": status,
                "isolation": isolation, "version": "6.0.0"
            })
        };
        let row = |name: &str, relay: serde_json::Value| {
            serde_json::json!({
                "name": name, "mode": "Idle", "relay": relay,
                "task": null, "reason": null, "quota": null
            })
        };
        let state = |own: serde_json::Value| -> ForagerState {
            let mut state =
                serde_json::to_value(ServiceStateMachine::initial_state()).unwrap();
            state["hive"] = serde_json::json!({
                "hub_url": "https://bees.example", "hive_name": "Bees",
                "description": null, "open_work_count": 0
            });
            state["relay"] = own;
            state["relays"] = serde_json::json!([
                row("Bees", relay("working", "podman")),
                row("docs", relay("ready", "docker")),
                row("old", relay("stopped", "docker")),
            ]);
            serde_json::from_value(state).unwrap()
        };
        let isolation = |state: &ForagerState, name: &str| {
            running(state, name).map(|relay| relay.isolation.clone())
        };
        let runs = state(relay("working", "podman"));
        assert_eq!(isolation(&runs, "bees").as_deref(), Some("podman"));
        assert_eq!(isolation(&runs, "docs").as_deref(), Some("docker"));
        assert_eq!(isolation(&runs, "old"), None);
        assert_eq!(isolation(&runs, "wasps"), None);
        assert_eq!(isolation(&state(serde_json::Value::Null), "bees"), None);
    }
}
