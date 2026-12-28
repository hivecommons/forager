//! The API key saved for one server never goes to another one: what becomes of
//! it when the address of the contributor's own server changes.
#![cfg(unix)]

use forager_core::hive::Hive;
use forager_core::hive::fake::FakeHiveClient;
use forager_core::hive::hivectl::HivectlClient;
use forager_core::keys::{FakeSecretStore, KeyError, Secret, SecretStore, ToolKeys};
use forager_core::protocol::{AuthToken, Command, Event};
use forager_core::service::client::send_command_in;
use forager_core::service::socket::SocketConfig;
use forager_core::service::state_machine::ServiceStateMachine;
use forager_core::service::{ForagerService, ServiceCommand, ServiceOptions};
use serde_json::{Value, json};
use std::future::Future;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::broadcast;

/// Made up.
const KEY: &str = "made-up-key-0123456789";
const NAME: &str = "ANTHROPIC_API_KEY";

fn set_key(tool: &str) -> Value {
    json!({"type": "SetToolKey", "tool": tool, "name": NAME, "key": KEY})
}

fn set_address(address: &str) -> Value {
    json!({"type": "SetToolAddress", "tool": "litellm", "address": address})
}

fn read(command: Value) -> Command {
    serde_json::from_value(command).unwrap()
}

/// A service that keeps keys in `store`.
fn service(store: Arc<dyn SecretStore>, dir: &Path) -> ServiceStateMachine {
    let hive = Arc::new(FakeHiveClient::new());
    hive.set_tool_keys(Arc::new(ToolKeys::new(store, dir.join("tool-keys.json"))));
    ServiceStateMachine::new(AuthToken::new(), broadcast::channel(16).0)
        .with_hive(hive)
        .with_settings_file(dir.join("settings.json"))
}

/// Send `command` as the window writes it. The answer is the state after it,
/// and the error it was refused with, if it was.
async fn send(sm: &mut ServiceStateMachine, command: Value) -> (Value, Option<String>) {
    let command = ServiceCommand::from(read(command));
    let events = sm.handle_command(command).await.unwrap();
    let refused = events.into_iter().find_map(|event| match event {
        Event::Error { code, text } => Some(format!("{code}: {text}")),
        _ => None,
    });
    (serde_json::to_value(sm.current_state()).unwrap(), refused)
}

#[tokio::test]
async fn a_saved_key_is_removed_when_the_server_changes_and_only_then() {
    for (new, kept) in [
        ("https://ai.example/team/v1", true),
        ("https://AI.example:443", true),
        ("https://other.example", false),
        ("http://ai.example", false),
        ("https://ai.example:4000", false),
        ("", false),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(FakeSecretStore::default());
        let mut sm = service(store.clone(), dir.path());
        // The key can be entered before the first address.
        for command in [set_key("openrouter"), set_key("litellm"), set_address("https://ai.example")] {
            assert_eq!(send(&mut sm, command).await.1, None);
        }
        let (state, refused) = send(&mut sm, set_address(new)).await;
        assert_eq!(refused, None, "{new}");
        let saved = store.get("litellm", NAME).unwrap().is_some();
        assert_eq!((saved, state["tool_keys"]["litellm"] == json!([NAME])), (kept, kept), "{new}");
        assert_eq!(state["tool_addresses"]["litellm"].is_null(), new.is_empty(), "{new}");
        // The key of another tool is for another server.
        assert_eq!(state["tool_keys"]["openrouter"], json!([NAME]), "{new}");
        assert!(store.get("openrouter", NAME).unwrap().is_some(), "{new}");
    }
}

/// The window sends a key with the address it was entered for. When another
/// server's is saved by then, as after a change that waited for the password
/// store, the key is not saved beside it.
#[tokio::test]
async fn a_key_is_saved_only_for_the_server_it_was_entered_for() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(FakeSecretStore::default());
    let mut sm = service(store.clone(), dir.path());
    let key_for = |address: &str| {
        let mut command = set_key("litellm");
        command["address"] = json!(address);
        command
    };
    for address in ["https://b.example", "https://c.example"] {
        assert_eq!(send(&mut sm, set_address(address)).await.1, None);
    }
    for other in ["https://b.example", ""] {
        let (state, refused) = send(&mut sm, key_for(other)).await;
        assert_eq!(
            refused.as_deref(),
            Some("TOOL_KEY: The address changed before the key was saved. Enter the key for the new server."),
            "{other}"
        );
        assert!(state["tool_keys"].is_null(), "{state}");
        assert_eq!(store.get("litellm", NAME), Ok(None));
    }
    // The same server, as it was typed.
    assert_eq!(send(&mut sm, key_for("https://C.example/team/v1")).await.1, None);
    assert_eq!(store.get("litellm", NAME), Ok(Some(Secret::new(KEY))));
    // Nothing is saved for a server that is not there any more.
    assert_eq!(send(&mut sm, set_address("")).await.1, None);
    assert!(send(&mut sm, key_for("https://c.example")).await.1.is_some());
    assert_eq!(store.get("litellm", NAME), Ok(None));
    // A window from before says no address.
    assert_eq!(send(&mut sm, set_key("litellm")).await.1, None);
}

/// The address stays with its key when the password store cannot remove it. The
/// store is not asked when there is nothing to remove.
#[tokio::test]
async fn an_address_stays_when_its_key_cannot_be_removed() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(FakeSecretStore::default());
    let mut sm = service(store.clone(), dir.path());
    store.set_broken(true);
    for address in ["https://first.example", "https://ai.example"] {
        assert_eq!(send(&mut sm, set_address(address)).await.1, None);
    }
    store.set_broken(false);
    assert_eq!(send(&mut sm, set_key("litellm")).await.1, None);
    store.set_broken(true);
    assert_eq!(send(&mut sm, set_address("https://ai.example/team")).await.1, None);

    let (state, refused) = send(&mut sm, set_address("https://other.example")).await;
    let refused = refused.expect("the address was changed");
    assert!(refused.starts_with("TOOL_KEY: ") && refused.contains("password store"), "{refused}");
    assert_eq!(state["tool_addresses"]["litellm"], "https://ai.example/team");
    assert_eq!(state["tool_keys"]["litellm"], json!([NAME]));
}

/// A password store that is locked: each time it is asked, it says so, and
/// answers once the contributor has unlocked it.
struct Locked {
    keys: FakeSecretStore,
    asked: Sender<()>,
    unlocked: Mutex<Receiver<()>>,
}

impl Locked {
    /// The store, what tells that it is asked, and what unlocks it.
    fn new() -> (Arc<Self>, Receiver<()>, Sender<()>) {
        let ((asked, is_asked), (unlock, unlocked)) = (channel(), channel());
        let (keys, unlocked) = (FakeSecretStore::default(), Mutex::new(unlocked));
        (Arc::new(Self { keys, asked, unlocked }), is_asked, unlock)
    }

    fn wait(&self) {
        self.asked.send(()).unwrap();
        let unlocked = self.unlocked.lock().unwrap();
        unlocked.recv_timeout(Duration::from_secs(30)).unwrap();
    }
}

impl SecretStore for Locked {
    fn get(&self, tool: &str, name: &str) -> Result<Option<Secret>, KeyError> {
        self.wait();
        self.keys.get(tool, name)
    }
    fn set(&self, tool: &str, name: &str, value: &Secret) -> Result<(), KeyError> {
        self.wait();
        self.keys.set(tool, name, value)
    }
    fn remove(&self, tool: &str, name: &str) -> Result<(), KeyError> {
        self.keys.remove(tool, name)
    }
}

/// Run `work` to its end in a runtime of its own, as a process does.
fn run<T>(work: impl Future<Output = T>) -> T {
    let mut runtime = tokio::runtime::Builder::new_current_thread();
    runtime.enable_all().build().unwrap().block_on(work)
}

/// While the desktop asks to unlock the store, a change of the address waits,
/// and the service goes on answering the other windows.
#[test]
fn the_service_answers_while_a_new_address_waits_for_the_store() {
    let dir = tempfile::tempdir().unwrap();
    let (store, is_asked, unlock) = Locked::new();
    let hive = Arc::new(FakeHiveClient::new());
    hive.set_tool_keys(Arc::new(ToolKeys::new(store, dir.path().join("tool-keys.json"))));
    let options = ServiceOptions {
        hive: Some(hive),
        settings_file: Some(dir.path().join("settings.json")),
    };
    let socket = SocketConfig::in_dir(dir.path(), AuthToken::new());
    let (runs, is_running) = channel();
    std::thread::spawn(move || {
        run(async {
            let _service = ForagerService::start_with(socket, options).await.unwrap();
            runs.send(()).unwrap();
            std::future::pending::<()>().await
        })
    });
    is_running.recv_timeout(Duration::from_secs(30)).unwrap();
    let window = |command: Value| {
        let dir = dir.path().to_owned();
        std::thread::spawn(move || run(send_command_in(&dir, read(command))))
    };

    let key = window(set_key("litellm"));
    is_asked.recv_timeout(Duration::from_secs(30)).unwrap();
    let address = window(set_address("https://ai.example"));
    std::thread::sleep(Duration::from_millis(300));
    let other = window(json!({"type": "SetTaskLimit", "tool": "litellm", "limit": 5}));
    let other = other.join().unwrap();
    assert!(!key.is_finished(), "the store was not waited for");
    unlock.send(()).unwrap();
    assert!(other.is_ok(), "another window got no answer: {:?}", other.err());
    key.join().unwrap().unwrap();
    let state = serde_json::to_value(address.join().unwrap().unwrap()).unwrap();
    assert_eq!(state["tool_addresses"]["litellm"], "https://ai.example");
}

/// A start that waits for the store to be unlocked gives the key to the server
/// it is for, also when the contributor enters another server meanwhile.
#[test]
fn a_start_takes_the_key_and_the_address_of_one_server() {
    let dir = tempfile::tempdir().unwrap();
    let (store, is_asked, unlock) = Locked::new();
    let keys = Arc::new(ToolKeys::new(store.clone(), dir.path().join("tool-keys.json")));
    unlock.send(()).unwrap();
    keys.save("litellm", NAME, &Secret::new(KEY)).unwrap();
    is_asked.recv().unwrap();
    keys.save_address("litellm", "https://ai.example").unwrap();

    let client = HivectlClient::lazy(Some(stand_in(dir.path()))).with_tool_keys(keys.clone());
    let start = std::thread::spawn(move || {
        client.relay_start_with_tool("bees", 20, None, "litellm", None, None)
    });
    is_asked.recv_timeout(Duration::from_secs(30)).unwrap();
    let change = std::thread::spawn(move || keys.save_address("litellm", "https://other.example"));
    // It must not be able to finish before the start has what it needs.
    std::thread::sleep(Duration::from_millis(300));
    unlock.send(()).unwrap();
    change.join().unwrap().unwrap();
    start.join().unwrap().unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.path().join("hivectl.start")).unwrap(),
        format!("https://ai.example {KEY}\n")
    );
}

/// A stand-in for hivectl that writes down the address and the key of a start.
fn stand_in(dir: &Path) -> String {
    let program = dir.join("hivectl");
    let script = r#"#!/bin/sh
case "$1 $2" in
"hives list") echo '[]' ;;
"relay start") echo "$HIVE_LITELLM_ENDPOINT $ANTHROPIC_API_KEY" > "$0.start" ;;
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
    program.display().to_string()
}
