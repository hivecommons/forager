//! A failed add or remove of a named relay leaves one line in the log, as the
//! other relay verbs do: the Feedback page attaches the log to a report, so a
//! repeated failure has to be in it.

mod captured_log;

use forager_core::hive::fake::FakeHiveClient;
use forager_core::hive::HiveError;
use forager_core::join::CONSENT_STATEMENT_NUMBER;
use forager_core::protocol::AuthToken;
use forager_core::service::state_machine::ServiceStateMachine;
use forager_core::service::ServiceCommand;
use forager_core::state::{CheckResult, SetupPrerequisites};
use std::path::Path;
use std::sync::Arc;
use tokio::sync::broadcast;

/// The lines about a relay that could not be added or removed.
fn add_remove_relay() -> Vec<String> {
    captured_log::take(&["could not add the relay", "could not remove the relay"])
}

fn checks() -> SetupPrerequisites {
    SetupPrerequisites {
        container_runtime: CheckResult::Ok,
        hivectl: CheckResult::Ok,
        github_signin: CheckResult::Ok,
        claude_signin: CheckResult::Ok,
    }
}

async fn send(machine: &mut ServiceStateMachine, command: ServiceCommand) {
    machine.handle_command(command).await.unwrap();
}

/// A machine that has joined `bees` with consent and runs no relay.
async fn joined_machine(hive: &Arc<FakeHiveClient>, dir: &Path) -> ServiceStateMachine {
    captured_log::start();
    let (shutdown, _) = broadcast::channel(16);
    let mut machine = ServiceStateMachine::new(AuthToken::new(), shutdown)
        .with_hive(hive.clone())
        .with_settings_file(dir.join("settings.json"));
    send(&mut machine, ServiceCommand::UpdateSetup { checks: checks() }).await;
    let join = ServiceCommand::JoinHive {
        hub: "https://hub.example.com".into(),
        address: None,
        hive: "bees".into(),
    };
    send(&mut machine, join).await;
    let consent = ServiceCommand::GiveConsent { statement: CONSENT_STATEMENT_NUMBER };
    send(&mut machine, consent).await;
    machine
}

/// Add the relay `docs`. The model and effort are ones a relay takes
/// (`claude-opus-5-5` and `high`, as the settings tests save): an add given
/// none is refused `MODEL_REQUIRED` before hivectl is ever asked, so no hive
/// call could fail.
fn add() -> ServiceCommand {
    ServiceCommand::AddRelay {
        name: "docs".into(),
        role: None,
        model: "claude-opus-5-5".into(),
        effort: "high".into(),
        tool: None,
    }
}

#[tokio::test]
async fn a_relay_that_cannot_be_added_leaves_one_warning() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    let mut machine = joined_machine(&hive, dir.path()).await;

    // hivectl refuses the add itself.
    hive.set_fail("hive_add_relay", HiveError::Other("hivectl refused".into()));
    send(&mut machine, add()).await;
    assert_eq!(add_remove_relay(), ["WARN could not add the relay docs: hivectl refused"]);

    // The collision pre-check reads the listing before the add is attempted;
    // a listing that fails refuses the add the same way.
    hive.clear_fail("hive_add_relay");
    hive.set_fail("joined_hives", HiveError::Other("hivectl did not answer".into()));
    send(&mut machine, add()).await;
    assert_eq!(
        add_remove_relay(),
        ["WARN could not add the relay docs: hivectl did not answer"]
    );
}

#[tokio::test]
async fn a_relay_that_cannot_be_removed_leaves_one_warning() {
    let dir = tempfile::tempdir().unwrap();
    let hive = Arc::new(FakeHiveClient::new());
    let mut machine = joined_machine(&hive, dir.path()).await;
    send(&mut machine, add()).await;
    assert_eq!(add_remove_relay(), [""; 0]);

    hive.set_fail("hive_remove_relay", HiveError::Other("hivectl refused".into()));
    let remove = ServiceCommand::RemoveRelay { name: "docs".into() };
    send(&mut machine, remove).await;
    assert_eq!(add_remove_relay(), ["WARN could not remove the relay docs: hivectl refused"]);
}
