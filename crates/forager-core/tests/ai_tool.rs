//! Lending agy (Google's Antigravity CLI) in place of Claude Code. The tests
//! talk to the service the way the window does, in the protocol's JSON.

use forager_core::hive::fake::FakeHiveClient;
use forager_core::hive::{Hive, HiveError};
use forager_core::join::CONSENT_STATEMENT_NUMBER;
use forager_core::protocol::{AuthToken, Command, Event};
use forager_core::service::state_machine::ServiceStateMachine;
use forager_core::service::ServiceCommand;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;
use tokio::sync::broadcast;

/// A service that keeps its settings in `dir`, with every setup check passed.
/// Claude Code is signed in only when `claude` says so.
async fn service(hive: Arc<dyn Hive>, dir: &Path, claude: bool) -> ServiceStateMachine {
    let (tx, _rx) = broadcast::channel(16);
    let mut sm = ServiceStateMachine::new(AuthToken::new(), tx)
        .with_hive(hive)
        .with_settings_file(dir.join("settings.json"));
    let claude = if claude {
        json!("Ok")
    } else {
        json!({"Missing": {"fix": "Sign in."}})
    };
    let checks = json!({
        "container_runtime": "Ok", "hivectl": "Ok", "github_signin": "Ok", "claude_signin": claude,
    });
    send(&mut sm, json!({"type": "UpdateSetup", "checks": checks})).await;
    sm
}

/// Send `command` as the window writes it. The answer is the state after it,
/// and the code of the error it was refused with, if it was.
async fn send(sm: &mut ServiceStateMachine, command: Value) -> (Value, Option<String>) {
    let command: Command = serde_json::from_value(command.clone())
        .unwrap_or_else(|e| panic!("the service does not know the command {command}: {e}"));
    let events = sm
        .handle_command(ServiceCommand::from(command))
        .await
        .unwrap();
    let refused = events.into_iter().find_map(|event| match event {
        Event::Error { code, .. } => Some(code),
        _ => None,
    });
    (serde_json::to_value(sm.current_state()).unwrap(), refused)
}

async fn join(sm: &mut ServiceStateMachine, hive: &str) -> Value {
    let hub = "https://hub.example.com";
    let (state, refused) = send(sm, json!({"type": "JoinHive", "hub": hub, "hive": hive})).await;
    assert_eq!(refused, None);
    state
}

fn set_tool(tool: &str) -> Value {
    json!({"type": "SetTool", "tool": tool})
}

fn consent() -> Value {
    json!({"type": "GiveConsent", "statement": CONSENT_STATEMENT_NUMBER})
}

fn set_model(model: &str) -> Value {
    json!({"type": "SetModel", "hive": "bees", "model": model, "effort": "high"})
}

/// Claude Code is the tool until another is chosen, and the settings file does
/// not mention one until then.
#[tokio::test]
async fn claude_code_stays_the_tool_until_another_is_chosen() {
    let dir = tempfile::tempdir().unwrap();
    let mut sm = service(Arc::new(FakeHiveClient::new()), dir.path(), true).await;
    join(&mut sm, "bees").await;
    let (state, _) = send(&mut sm, consent()).await;
    assert_eq!(state["tool"], "claude");
    let written = std::fs::read_to_string(dir.path().join("settings.json")).unwrap();
    assert!(!written.contains("\"tool\""), "{written}");
}

/// The tool is kept over a restart, and a name Forager does not know is
/// refused.
#[tokio::test]
async fn the_chosen_tool_is_saved() {
    let dir = tempfile::tempdir().unwrap();
    let mut sm = service(Arc::new(FakeHiveClient::new()), dir.path(), true).await;
    let (state, refused) = send(&mut sm, set_tool("agy")).await;
    assert_eq!((&state["tool"], refused), (&json!("agy"), None));

    let mut again = service(Arc::new(FakeHiveClient::new()), dir.path(), true).await;
    let (state, refused) = send(&mut again, set_tool("no-such-tool")).await;
    assert_eq!(
        (&state["tool"], refused.as_deref()),
        (&json!("agy"), Some("UNKNOWN_TOOL"))
    );
}

/// Consent is given once: another tool does not ask for it again.
#[tokio::test]
async fn another_tool_needs_no_new_consent() {
    let dir = tempfile::tempdir().unwrap();
    let mut sm = service(Arc::new(FakeHiveClient::new()), dir.path(), true).await;
    join(&mut sm, "bees").await;
    let (state, _) = send(&mut sm, consent()).await;
    assert_eq!(state["setup"]["consent"], "Ok");

    let (state, _) = send(&mut sm, set_tool("agy")).await;
    assert_eq!(state["setup"]["consent"], "Ok");
    let (_, refused) = send(&mut sm, json!({"type": "Start"})).await;
    assert_eq!(refused, None);
}

/// Each tool keeps the model and effort chosen for it, and Claude Code's stay
/// where they were in the settings file.
#[tokio::test]
async fn each_tool_keeps_its_own_model() {
    let dir = tempfile::tempdir().unwrap();
    let mut sm = service(Arc::new(FakeHiveClient::new()), dir.path(), true).await;
    join(&mut sm, "bees").await;
    send(&mut sm, set_model("claude-opus-5-5")).await;
    let (state, _) = send(&mut sm, set_tool("agy")).await;
    assert_eq!(state.get("relay_model"), None);
    let (state, _) = send(&mut sm, set_model("gemini-helium-high")).await;
    assert_eq!(state["relay_model"]["model"], "gemini-helium-high");
    let (state, _) = send(&mut sm, set_tool("claude")).await;
    assert_eq!(state["relay_model"]["model"], "claude-opus-5-5");

    let written = std::fs::read_to_string(dir.path().join("settings.json")).unwrap();
    let written: Value = serde_json::from_str(&written).unwrap();
    assert_eq!(written["relay_models"]["bees"]["model"], "claude-opus-5-5");
}

/// A contributor who lends agy does not need Claude Code.
#[tokio::test]
async fn agy_starts_without_a_claude_code_sign_in() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(FakeHiveClient::new());
    let mut sm = service(fake.clone(), dir.path(), false).await;
    join(&mut sm, "bees").await;
    send(&mut sm, consent()).await;
    let (_, refused) = send(&mut sm, json!({"type": "Start"})).await;
    assert_eq!(refused.as_deref(), Some("SETUP_INCOMPLETE"));

    send(&mut sm, set_tool("agy")).await;
    send(&mut sm, consent()).await;
    let (_, refused) = send(&mut sm, json!({"type": "Start"})).await;
    assert_eq!(refused, None);
    assert!(fake.is_relay_started());
}

/// A running relay goes on with its tool, so the tool cannot change under it.
#[tokio::test]
async fn the_tool_cannot_change_while_a_relay_runs() {
    let dir = tempfile::tempdir().unwrap();
    let mut sm = service(Arc::new(FakeHiveClient::new()), dir.path(), true).await;
    join(&mut sm, "bees").await;
    send(&mut sm, consent()).await;
    send(&mut sm, json!({"type": "Start"})).await;
    let (state, refused) = send(&mut sm, set_tool("agy")).await;
    assert_eq!(refused.as_deref(), Some("TOOL_WHILE_RUNNING"));
    assert_eq!(state["tool"], "claude");

    send(&mut sm, json!({"type": "Quit", "finish_first": false})).await;
    let (state, refused) = send(&mut sm, set_tool("agy")).await;
    assert_eq!((&state["tool"], refused), (&json!("agy"), None));
}

fn add(name: &str, tool: &str, model: &str) -> Value {
    json!({"type": "AddRelay", "name": name, "tool": tool, "model": model, "effort": "high"})
}

/// A relay beside the hive's own runs the tool it was added with, whichever
/// tool the hive's own relay runs, once the contributor agreed.
#[tokio::test]
async fn a_named_relay_runs_the_tool_it_was_added_with() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(FakeHiveClient::new());
    // Claude Code is not signed in, which only a relay of it needs.
    let mut sm = service(fake.clone(), dir.path(), false).await;
    join(&mut sm, "bees").await;
    for command in [
        add("scan", "codex", "gpt-6.2-sol"),
        add("docs", "claude", "claude-opus-5-5"),
    ] {
        assert_eq!(send(&mut sm, command).await.1, None);
    }
    let joined = serde_json::to_value(fake.joined_hives().unwrap()).unwrap();
    assert_eq!(joined[0]["relay_tools"], json!({"scan": "codex", "docs": "claude"}));

    let start = |name: &str| json!({"type": "Start", "relay": name});
    let refused = send(&mut sm, start("scan")).await.1;
    assert_eq!(refused.as_deref(), Some("CONSENT_NEEDED"));
    send(&mut sm, consent()).await;
    let (state, refused) = send(&mut sm, start("scan")).await;
    assert_eq!(refused, None);
    assert_eq!(state["relays"][0]["name"], "scan");
    let refused = send(&mut sm, start("docs")).await.1;
    assert_eq!(refused.as_deref(), Some("SETUP_INCOMPLETE"));
}

/// A tool Forager cannot lend is not saved with a relay.
#[tokio::test]
async fn a_relay_is_not_added_with_an_unknown_tool() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(FakeHiveClient::new());
    let mut sm = service(fake.clone(), dir.path(), true).await;
    join(&mut sm, "bees").await;
    let refused = send(&mut sm, add("scan", "no-such-tool", "some-model")).await.1;
    assert_eq!(refused.as_deref(), Some("UNKNOWN_TOOL"));
    assert!(fake.relay_adds().is_empty());
}

/// An agy relay that is not signed in gives no quota reading. It is kept, held,
/// so the contributor can sign in inside its container, and works once a
/// reading comes.
#[tokio::test]
async fn an_agy_relay_waits_for_its_sign_in() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(FakeHiveClient::new());
    fake.set_late_reading(
        std::time::Duration::from_secs(3600),
        serde_json::from_value(json!({"source": "automatic", "left_percent": 80})).unwrap(),
    );
    let mut sm = service(fake.clone(), dir.path(), true).await;
    join(&mut sm, "bees").await;
    send(&mut sm, set_tool("agy")).await;
    send(&mut sm, consent()).await;
    let (state, refused) = send(&mut sm, json!({"type": "Start"})).await;
    assert_eq!(refused, None);
    assert_eq!(state["mode"], "NeedsAttention");
    assert!(
        state["reason"]["AgySignInNeeded"].is_object(),
        "{}",
        state["reason"]
    );
    assert_eq!(
        fake.get_relay_status().status,
        "draining",
        "it takes no task meanwhile"
    );
}

/// A service that works for the hive `bees` with Codex, agreed to. Claude Code
/// is not signed in, which Codex does not need.
async fn with_codex(fake: &Arc<FakeHiveClient>, dir: &Path) -> ServiceStateMachine {
    let mut sm = service(fake.clone(), dir, false).await;
    join(&mut sm, "bees").await;
    let (state, refused) = send(&mut sm, set_tool("codex")).await;
    assert_eq!((&state["tool"], refused), (&json!("codex"), None));
    send(&mut sm, consent()).await;
    sm
}

/// Codex is lent with the sign-in it has on this computer.
#[tokio::test]
async fn codex_starts_without_a_claude_code_sign_in() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(FakeHiveClient::new());
    let mut sm = with_codex(&fake, dir.path()).await;
    let (state, refused) = send(&mut sm, json!({"type": "Start"})).await;
    assert_eq!((refused, state["reason"].get("ToolSignInNeeded")), (None, None));
    assert!(fake.is_relay_started());
}

/// hive's container ends at once when Codex is not signed in, and hivectl
/// prints the end of its log. The reason says what to do, not what it printed.
#[tokio::test]
async fn a_codex_relay_that_is_not_signed_in_says_how_to_sign_in() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(FakeHiveClient::new());
    fake.set_fail(
        "relay_start",
        HiveError::HivectlFailed {
            command: "hivectl relay start".into(),
            code: 1,
            stderr: "Error: relay did not start: the relay supervisor exited before the relay \
                     wrote its first status\nERROR: codex CLI is installed but not authenticated.\n\
                     Run: CODEX_HOME=${CODEX_HOME:-$HOME/.codex} codex login --device-auth\n\
                     Error: the contributor container exited during startup (exit code 1)\n"
                .into(),
        },
    );
    let mut sm = with_codex(&fake, dir.path()).await;
    let (state, _) = send(&mut sm, json!({"type": "Start"})).await;
    assert_eq!(
        state["reason"]["ToolSignInNeeded"]["action"],
        "Run codex login --device-auth in a terminal, then start again",
        "{}",
        state["reason"]
    );
}

/// Codex signed in with an API key runs, but says nothing about what is left.
#[tokio::test]
async fn a_codex_relay_without_a_reading_is_stopped_and_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(FakeHiveClient::new());
    fake.set_late_reading(
        std::time::Duration::from_secs(3600),
        serde_json::from_value(json!({"source": "automatic", "left_percent": 80})).unwrap(),
    );
    let mut sm = with_codex(&fake, dir.path()).await;
    let (state, _) = send(&mut sm, json!({"type": "Start"})).await;
    let action = state["reason"]["QuotaUnmeasurable"]["action"].as_str();
    assert!(
        action.is_some_and(|text| text.contains("only for a ChatGPT sign-in, not for an API key")),
        "{}",
        state["reason"]
    );
    assert_eq!(fake.get_relay_status().status, "stopped");
}
