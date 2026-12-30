//! The line that says the service is handling a command names the command
//! only, as the arrival line does: the payload can hold an address or a
//! name a contributor chose, and the log is the file the Feedback page
//! sends with a report.

mod captured_log;

use forager_core::protocol::AuthToken;
use forager_core::service::state_machine::ServiceStateMachine;
use forager_core::service::ServiceCommand;
use tokio::sync::broadcast;

/// Made up: values a contributor chose, which no log line may carry.
const ADDRESS: &str = "made-up-address.example.invalid";
const HUB: &str = "made-up-hub.example.invalid";
const HIVE: &str = "made-up-hive";

/// A machine as a window has before setup: every command still reaches the
/// line that names it.
fn machine() -> ServiceStateMachine {
    ServiceStateMachine::new(AuthToken::new(), broadcast::channel(16).0)
}

/// A command with an address and a command with a hive in their payloads
/// are handled: the log says each command's name, and nothing either of
/// them carries.
#[tokio::test]
async fn handling_a_command_logs_only_its_name() {
    captured_log::start();
    let mut machine = machine();
    machine
        .handle_command(ServiceCommand::SetToolAddress {
            tool: "made-up-tool".into(),
            address: ADDRESS.into(),
        })
        .await
        .unwrap();
    machine
        .handle_command(ServiceCommand::JoinHive {
            hub: HUB.into(),
            address: Some(ADDRESS.into()),
            hive: HIVE.into(),
        })
        .await
        .unwrap();

    // One line per command, and it names the command only. The empty word
    // matches every line, so `lines` is all of them.
    let lines = captured_log::take(&[""]);
    let handling: Vec<String> = lines
        .iter()
        .filter(|line| line.contains("Handling command"))
        .cloned()
        .collect();
    assert_eq!(
        handling,
        [
            "DEBUG Handling command: SetToolAddress",
            "DEBUG Handling command: JoinHive",
        ]
    );

    // Nothing either command carries reaches any line, of any level.
    for line in &lines {
        assert!(
            !line.contains(ADDRESS) && !line.contains(HUB) && !line.contains(HIVE),
            "a payload value reached the log: {line}"
        );
    }
}
