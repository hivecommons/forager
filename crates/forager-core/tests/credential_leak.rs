//! Credential leak scan (issue #21): plant a token where Forager handles
//! one, then scan its logs, diagnostics and rendered status output for it.

use forager_core::hive::hivectl::HivectlClient;
use forager_core::hive::{Hive, HiveError};
use forager_core::reason::Reason;
use forager_core::service::state_machine::ServiceStateMachine;
use forager_core::state::{ForagerState, Mode};
use forager_core::status::{fallback_notice, surface, StatusKind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Metadata, Subscriber};

/// Built by concatenation so the source does not look like a bare
/// credential to secret scanners.
const PLANTED: &str = concat!("ghp_", "aBcDeFgHiJkLmNoPqRsTuVwXyZ0123456789");

/// A subscriber that keeps every event it sees as text.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<String>>>);

struct Text<'a>(&'a mut String);

impl Visit for Text<'_> {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.push_str(&format!("{}={:?} ", field.name(), value));
    }
}

impl Subscriber for Captured {
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }
    fn record(&self, _: &Id, _: &Record<'_>) {}
    fn record_follows_from(&self, _: &Id, _: &Id) {}
    fn event(&self, event: &Event<'_>) {
        let mut line = String::new();
        event.record(&mut Text(&mut line));
        self.0.lock().unwrap().push(line);
    }
    fn enter(&self, _: &Id) {}
    fn exit(&self, _: &Id) {}
}

fn assert_clean(what: &str, text: &str) {
    assert!(!text.contains(PLANTED), "{what} carries the planted token: {text}");
    assert!(!text.contains("ghp_"), "{what} carries a token prefix: {text}");
}

/// A stand-in hivectl that echoes what it is given, on every channel it
/// has, and records its command lines.
fn echoing_hivectl(dir: &Path, leak_on: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;

    let script = dir.join("hivectl");
    let body = format!(
        r#"#!/bin/sh
echo "$*" >> '{argv}'
if [ "$1" = version ]; then echo '{{"success":true,"data":{{"version":"6.4.0"}}}}'; exit 0; fi
if [ "$1" = contribute ] && [ "$2" = github-sign-in ]; then
  tok=$(cat); echo "$tok" >&2; echo "{{\"ok\":false,\"error\":\"$tok\"}}"; exit 1
fi
if [ "$1" = {leak_on} ]; then echo '{token}'; echo '{token}' >&2; exit 1; fi
echo "unknown command: $*" >&2; exit 1
"#,
        argv = dir.join("argv").display(),
        leak_on = leak_on,
        token = PLANTED
    );
    std::fs::write(&script, body).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    script
}

fn client_for(script: &Path) -> HivectlClient {
    // A forking test thread can make exec fail briefly with "text file busy".
    for _ in 0..20 {
        if let Ok(client) = HivectlClient::new(Some(script.display().to_string())) {
            return client;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    panic!("stand-in hivectl did not start");
}

fn scratch_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("forager-leak-{}-{}", name, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Everything Forager renders for an error: its messages, its diagnostics
/// and the status surfaces a state carrying its reason produces.
fn rendered(error: &HiveError) -> Vec<(&'static str, String)> {
    let reason: Reason = error.to_reason();
    let state = ForagerState {
        mode: Mode::NeedsAttention,
        reason: Some(reason.clone()),
        ..ServiceStateMachine::initial_state()
    };
    let notice = fallback_notice(Some(StatusKind::Working), &state)
        .map(|n| format!("{} {}", n.title, n.body))
        .unwrap_or_default();
    let status = surface(&state);
    vec![
        ("display", error.to_string()),
        ("debug", format!("{error:?}")),
        ("reason text", reason.text().to_string()),
        ("reason action", reason.action().unwrap_or_default().to_string()),
        ("state json", serde_json::to_string(&state).unwrap()),
        ("state debug", format!("{state:?}")),
        ("window title", status.title),
        ("tray summary", status.summary),
        ("fallback notice", notice),
    ]
}

#[test]
fn a_token_in_hivectl_output_never_reaches_logs_or_rendered_status() {
    let dir = scratch_dir("output");
    let captured = Captured::default();
    let _guard = tracing::subscriber::set_default(captured.clone());

    for command in ["relay", "hives"] {
        let client = client_for(&echoing_hivectl(&dir, command));
        let error = match command {
            "relay" => client.relay_status("test-hive").map(|_| ()).unwrap_err(),
            _ => client.joined_hives().map(|_| ()).unwrap_err(),
        };
        assert!(matches!(error, HiveError::TokenLeaked), "{command}: {error:?}");
        for (what, text) in rendered(&error) {
            assert_clean(what, &text);
        }
    }

    for line in captured.0.lock().unwrap().iter() {
        assert_clean("log line", line);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_token_given_to_sign_in_stays_off_the_command_line_and_out_of_errors() {
    let dir = scratch_dir("signin");
    let captured = Captured::default();
    let _guard = tracing::subscriber::set_default(captured.clone());
    let script = echoing_hivectl(&dir, "never");
    let client = client_for(&script);

    // The stand-in echoes the token back and fails.
    let error = client.github_sign_in(PLANTED).unwrap_err();
    for (what, text) in rendered(&error) {
        assert_clean(what, &text);
    }

    // The token travels on stdin only: no hivectl command line carries it.
    let argv = std::fs::read_to_string(dir.join("argv")).unwrap();
    assert!(argv.contains("github-sign-in --stdin"), "argv: {argv}");
    assert_clean("hivectl command lines", &argv);

    for line in captured.0.lock().unwrap().iter() {
        assert_clean("log line", line);
    }
    let _ = std::fs::remove_dir_all(&dir);
}
