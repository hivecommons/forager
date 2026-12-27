//! AI tools that are given a key and the address of a server in Preferences,
//! in place of a sign-in. The tests talk to the service the way the window
//! does, in the protocol's JSON.
#![cfg(unix)]

use forager_core::hive::fake::FakeHiveClient;
use forager_core::hive::hivectl::HivectlClient;
use forager_core::hive::{Hive, RelayModel};
use forager_core::keys::{FakeSecretStore, Secret, ToolKeys};
use forager_core::protocol::{AuthToken, Command, Event};
use forager_core::service::state_machine::ServiceStateMachine;
use forager_core::service::ServiceCommand;
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast;

/// Made up.
const KEY: &str = "made-up-key-0123456789";

fn keys(store: &Arc<FakeSecretStore>, dir: &Path) -> Arc<ToolKeys> {
    Arc::new(ToolKeys::new(store.clone(), dir.join("tool-keys.json")))
}

/// What a relay start of `tool` hands hivectl: its AI tool, the address, the
/// key and the usage guard. The stand-in writes them down and starts nothing.
fn handed_on(tool: &str, store: &Arc<FakeSecretStore>, dir: &Path) -> String {
    let program = dir.join("hivectl");
    let script = r#"#!/bin/sh
case "$1 $2" in
"hives list") echo '[]' ;;
"version -o") cat "$0.version" ;;
"relay start") echo "${ANTHROPIC_API_KEY-unset} ${ANTHROPIC_AUTH_TOKEN-unset} ${HIVE_LITELLM_API_KEY-unset}" > "$0.both"
    echo "$AGENT_BACKEND ${HIVE_LITELLM_ENDPOINT-none} ${ANTHROPIC_API_KEY-none} $HIVE_CONTRIBUTOR_QUOTA_GUARD" > "$0.start" ;;
esac
"#;
    std::fs::write(&program, script).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    // A forking test thread can make exec fail briefly with "text file busy".
    for _ in 0..500 {
        if std::process::Command::new(&program).status().is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let client = HivectlClient::lazy(Some(program.display().to_string())).with_tool_keys(keys(store, dir));
    client.relay_start_with_tool("bees", 20, None, tool, None, Some(3)).unwrap();
    std::fs::read_to_string(dir.join("hivectl.start")).unwrap()
}

/// A service with its files in `dir`, every setup check passed but Claude
/// Code's sign-in, that works for the hive `bees`.
async fn service(
    hive: &Arc<FakeHiveClient>,
    store: &Arc<FakeSecretStore>,
    dir: &Path,
) -> ServiceStateMachine {
    hive.set_tool_keys(keys(store, dir));
    let mut sm = ServiceStateMachine::new(AuthToken::new(), broadcast::channel(16).0)
        .with_hive(hive.clone())
        .with_settings_file(dir.join("settings.json"));
    let checks = json!({
        "container_runtime": "Ok", "hivectl": "Ok", "github_signin": "Ok",
        "claude_signin": {"Missing": {"fix": "Sign in."}},
    });
    send(&mut sm, json!({"type": "UpdateSetup", "checks": checks})).await;
    let join = json!({"type": "JoinHive", "hub": "https://hub.example.com", "hive": "bees"});
    assert_eq!(send(&mut sm, join).await.1, None);
    sm
}

/// Send `command` as the window writes it. The answer is the state after it,
/// and the error it was refused with, if it was.
async fn send(sm: &mut ServiceStateMachine, command: Value) -> (Value, Option<String>) {
    let command: Command = serde_json::from_value(command.clone())
        .unwrap_or_else(|e| panic!("the service does not know the command {command}: {e}"));
    let events = sm.handle_command(ServiceCommand::from(command)).await.unwrap();
    let refused = events.into_iter().find_map(|event| match event {
        Event::Error { code, text } => Some(format!("{code}: {text}")),
        _ => None,
    });
    (serde_json::to_value(sm.current_state()).unwrap(), refused)
}

/// Choose `tool`, which has to be one Forager knows, and agree to it.
async fn choose(sm: &mut ServiceStateMachine, tool: &str) {
    assert_eq!(send(sm, json!({"type": "SetTool", "tool": tool})).await.1, None);
    send(sm, json!({"type": "GiveConsent", "statement": forager_core::join::CONSENT_STATEMENT_NUMBER})).await;
}

fn set_key(tool: &str) -> Value {
    json!({"type": "SetToolKey", "tool": tool, "name": "ANTHROPIC_API_KEY", "key": KEY})
}

fn set_address(address: &str) -> Value {
    json!({"type": "SetToolAddress", "tool": "litellm", "address": address})
}

/// OpenRouter is Claude Code with another address and a key. Without the key a
/// start is refused before hivectl is asked.
#[tokio::test]
async fn openrouter_starts_with_its_key_and_address() {
    let dir = tempfile::tempdir().unwrap();
    let (hive, store) = <(Arc<FakeHiveClient>, Arc<FakeSecretStore>)>::default();
    let mut sm = service(&hive, &store, dir.path()).await;
    choose(&mut sm, "openrouter").await;
    let refused = send(&mut sm, json!({"type": "Start"})).await.1.unwrap_or_default();
    assert!(refused.starts_with("TOOL_KEY_NEEDED: "), "{refused}");
    assert!(refused.contains("API key") && refused.contains("Preferences"), "{refused}");
    assert_eq!(hive.relay_start_tools(), [""; 0]);

    let (state, refused) = send(&mut sm, set_key("openrouter")).await;
    assert_eq!(refused, None);
    assert_eq!(state["tool_keys"], json!({"openrouter": ["ANTHROPIC_API_KEY"]}));
    assert!(!state.to_string().contains(KEY));
    assert_eq!(send(&mut sm, json!({"type": "Start"})).await.1, None);
    assert_eq!(hive.relay_start_tools(), ["openrouter"]);
    assert_eq!(
        handed_on("openrouter", &store, dir.path()),
        format!("litellm https://openrouter.ai/api {KEY} off\n")
    );
}

/// A tool that needs a later hivectl than the others. An older one is not
/// asked to start it, and the reason says which one is needed.
#[tokio::test]
async fn a_tool_this_hivectl_is_too_old_for_says_which_one_it_needs() {
    let dir = tempfile::tempdir().unwrap();
    handed_on("codex", &Default::default(), dir.path());
    let program = dir.path().join("hivectl");
    let client = HivectlClient::lazy(Some(program.display().to_string()));
    let start = |tool: &str, version: &str| {
        let printed = json!({"schema": "hive.version/v1", "hivectl_version": version});
        std::fs::write(dir.path().join("hivectl.version"), printed.to_string()).unwrap();
        let _ = std::fs::remove_file(dir.path().join("hivectl.start"));
        let done = client.relay_start_with_tool("bees", 20, None, tool, None, Some(3));
        assert_eq!(done.is_ok(), dir.path().join("hivectl.start").exists());
        done.err().map(|error| error.to_string()).unwrap_or_default()
    };
    for (tool, older, first) in [
        // An older one can send the key to a server hive's own setup saved.
        ("openrouter", "6.438.1", "6.438.2"),
        ("litellm", "6.438.1", "6.438.2"),
        ("vllm", "6.438.1", "6.438.2"),
        ("llm-d", "6.438.1", "6.438.2"),
    ] {
        let refused = start(tool, older);
        assert!(refused.contains(&format!("needs hivectl {first} or newer")), "{tool}: {refused}");
        assert!(refused.contains(&format!("has {older}. Update hivectl")), "{tool}: {refused}");
        // A later release, and one built from source, which has no number.
        for version in [first, "99.0.0", "(devel)", "v0.0.0-20261221000000-abcdef123456"] {
            assert_eq!(start(tool, version), "", "{tool} with {version}");
        }
    }
    assert_eq!(start("codex", "6.400.0"), "");
}

/// The contributor's own server: its address is needed, a key is not.
#[tokio::test]
async fn litellm_starts_with_the_address_that_was_given() {
    let dir = tempfile::tempdir().unwrap();
    let (hive, store) = <(Arc<FakeHiveClient>, Arc<FakeSecretStore>)>::default();
    let mut sm = service(&hive, &store, dir.path()).await;
    choose(&mut sm, "litellm").await;
    let refused = send(&mut sm, json!({"type": "Start"})).await.1.unwrap_or_default();
    assert!(refused.starts_with("TOOL_KEY_NEEDED: "), "{refused}");
    assert!(refused.contains("address") && refused.contains("Preferences"), "{refused}");

    let (state, refused) = send(&mut sm, set_address(" http://proxy.example:4000/v1/ ")).await;
    assert_eq!(refused, None);
    assert_eq!(state["tool_addresses"], json!({"litellm": "http://proxy.example:4000"}));
    assert_eq!(
        handed_on("litellm", &store, dir.path()),
        "litellm http://proxy.example:4000 unused off\n"
    );
    assert_eq!(send(&mut sm, set_key("litellm")).await.1, None);
    assert_eq!(
        handed_on("litellm", &store, dir.path()),
        format!("litellm http://proxy.example:4000 {KEY} off\n")
    );
    // Another tool gets neither the address nor the stand-in for a key.
    assert!(handed_on("codex", &store, dir.path()).starts_with("codex none none"));

    // It is kept over a restart, until it is emptied.
    let mut sm = service(&hive, &store, dir.path()).await;
    let kept = serde_json::to_value(sm.current_state()).unwrap();
    assert_eq!(kept["tool_addresses"]["litellm"], "http://proxy.example:4000");
    let (state, _) = send(&mut sm, set_address("")).await;
    assert_eq!(state.get("tool_addresses"), None);
}

/// Another server of the contributor's own. Claude Code sends nothing without a
/// key, so a server that asks for none is given a stand-in for one.
#[tokio::test]
async fn a_server_of_your_own_starts_with_its_address_and_a_key_only_if_it_has_one() {
    for tool in ["llm-d", "vllm"] {
        let dir = tempfile::tempdir().unwrap();
        let (hive, store) = <(Arc<FakeHiveClient>, Arc<FakeSecretStore>)>::default();
        let mut sm = service(&hive, &store, dir.path()).await;
        choose(&mut sm, tool).await;
        let refused = send(&mut sm, json!({"type": "Start"})).await.1.unwrap_or_default();
        assert!(refused.contains("address"), "{refused}");

        let address = json!({"type": "SetToolAddress", "tool": tool, "address": "http://gpu.example:8000/v1"});
        assert_eq!(send(&mut sm, address).await.1, None);
        let started = |key: &str| format!("litellm http://gpu.example:8000 {key} off\n");
        assert_eq!(handed_on(tool, &store, dir.path()), started("unused"));
        let key = json!({"type": "SetToolKey", "tool": tool, "name": "ANTHROPIC_AUTH_TOKEN", "key": KEY});
        assert_eq!(send(&mut sm, key).await.1, None);
        assert_eq!(handed_on(tool, &store, dir.path()), started(""));
        assert_eq!(send(&mut sm, json!({"type": "Start"})).await.1, None);
        assert_eq!(hive.relay_start_tools(), [tool]);
    }
}

/// llm-d and vLLM take a key as a bearer token, which Claude Code sends when it
/// has the key in a variable of its own. The other of the two variables is
/// always emptied, and so is the one of hive's own setup: what the service's own
/// environment has there is for another server.
#[tokio::test]
async fn the_key_of_a_server_goes_in_the_variable_it_is_read_from() {
    let sent = |tool: &str, saved: Option<&str>| {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::<FakeSecretStore>::default();
        if let Some(name) = saved {
            keys(&store, dir.path()).save(tool, name, &Secret::new(KEY)).unwrap();
        }
        handed_on(tool, &store, dir.path());
        std::fs::read_to_string(dir.path().join("hivectl.both")).unwrap()
    };
    for tool in ["llm-d", "vllm"] {
        assert_eq!(sent(tool, Some("ANTHROPIC_AUTH_TOKEN")), format!(" {KEY} \n"), "{tool}");
        assert_eq!(sent(tool, None), "unused  \n", "{tool}");
    }
    for tool in ["litellm", "openrouter"] {
        assert_eq!(sent(tool, Some("ANTHROPIC_API_KEY")), format!("{KEY}  \n"), "{tool}");
    }
    assert_eq!(sent("codex", None), "unset unset unset\n");
}

#[tokio::test]
async fn an_address_a_relay_cannot_use_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let mut sm = service(&Default::default(), &Default::default(), dir.path()).await;
    for address in [
        "proxy.example",
        "ftp://proxy.example",
        "https://me:made-up@proxy.example",
        "https://made-up@proxy.example",
        "https://proxy.example/?key=made-up",
        "https://proxy.example/#x",
        "http://localhost:4000",
        "http://127.0.0.1:4000",
        "http://[::1]:4000",
        "http://0.0.0.0:4000",
        "https://proxy.example/$x",
    ] {
        let (state, refused) = send(&mut sm, set_address(address)).await;
        let refused = refused.unwrap_or_else(|| panic!("{address} was not refused"));
        assert!(refused.starts_with("TOOL_KEY: "), "{address}: {refused}");
        assert!(!refused.contains("made-up"), "{refused}");
        assert_eq!(state.get("tool_addresses"), None);
    }
    // OpenRouter's address is not one to choose.
    let other = json!({"type": "SetToolAddress", "tool": "openrouter", "address": "https://x.example"});
    assert!(send(&mut sm, other).await.1.is_some());
}

/// hivectl saves both tools as litellm. The relay still runs with the key and
/// the address of the one it was added with.
#[tokio::test]
async fn a_named_relay_keeps_the_tool_it_was_added_with() {
    let dir = tempfile::tempdir().unwrap();
    let (hive, store) = <(Arc<FakeHiveClient>, Arc<FakeSecretStore>)>::default();
    let mut sm = service(&hive, &store, dir.path()).await;
    choose(&mut sm, "openrouter").await;
    let add = json!({"type": "AddRelay", "name": "Scan", "tool": "openrouter",
        "model": "anthropic/claude-sonnet-5.6", "effort": "high"});
    let (state, refused) = send(&mut sm, add).await;
    assert_eq!(refused, None);
    assert_eq!(state["relay_tools"], json!({"scan": "openrouter"}));
    assert_eq!(hive.joined_hives().unwrap()[0].relay_tool("scan"), Some("openrouter"));

    // Also after a restart of the service, and with its key asked for.
    let mut sm = service(&hive, &store, dir.path()).await;
    let start = json!({"type": "Start", "relay": "Scan"});
    let refused = send(&mut sm, start.clone()).await.1.unwrap_or_default();
    assert!(refused.contains("API key"), "{refused}");
    send(&mut sm, set_key("openrouter")).await;
    assert_eq!(send(&mut sm, start).await.1, None);
    assert_eq!(hive.relay_start_tools(), ["openrouter"]);

    send(&mut sm, json!({"type": "Quit", "finish_first": false})).await;
    let (state, refused) = send(&mut sm, json!({"type": "RemoveRelay", "name": "Scan"})).await;
    assert_eq!((refused, state.get("relay_tools")), (None, None));
}

/// Before LiteLLM, vLLM and llm-d could be lent, OpenRouter was the only tool
/// hivectl calls litellm, and Forager kept no record of it. Such a relay still
/// is one of OpenRouter, also beside one that was added with LiteLLM.
#[tokio::test]
async fn a_relay_without_a_record_is_still_one_of_openrouter() {
    let dir = tempfile::tempdir().unwrap();
    let (hive, store) = <(Arc<FakeHiveClient>, Arc<FakeSecretStore>)>::default();
    let mut sm = service(&hive, &store, dir.path()).await;
    let model = RelayModel { model: "anthropic/claude-sonnet-5.6", effort: "high" };
    hive.hive_add_relay("bees", "old", "openrouter", model).unwrap();
    choose(&mut sm, "openrouter").await;
    choose(&mut sm, "litellm").await;
    assert_eq!(send(&mut sm, set_address("http://proxy.example:4000")).await.1, None);
    let add = json!({"type": "AddRelay", "name": "Own", "tool": "litellm",
        "model": "my-model", "effort": "high"});
    let (state, refused) = send(&mut sm, add).await;
    assert_eq!(refused, None);
    assert_eq!(state["relay_tools"], json!({"own": "litellm"}));

    // The address of LiteLLM is there, but the relay asks for OpenRouter's key.
    let start = |name: &str| json!({"type": "Start", "relay": name});
    let refused = send(&mut sm, start("old")).await.1.unwrap_or_default();
    assert!(refused.contains("API key"), "{refused}");
    send(&mut sm, set_key("openrouter")).await;
    assert_eq!(send(&mut sm, start("old")).await.1, None);
    assert_eq!(send(&mut sm, start("Own")).await.1, None);
    assert_eq!(hive.relay_start_tools(), ["openrouter", "litellm"]);
}
