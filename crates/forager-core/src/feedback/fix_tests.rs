//! Tests of the fixes made after the issue's patches were applied: the
//! system facts and what a relay is doing go through the removal like every
//! other string of the report, and Debian's names for its system are not
//! repositories. They are not in `tests.rs` because issue #497's step 4
//! holds that file as the commit that proves it.

use super::facts::{log_entries, Facts, RelayFact};
use super::remove::Private;
use super::tests::draft;
use super::*;

const LETTERS: &str = concat!("Ab1Cd2Ef3Gh4Ij5Kl6", "Mn7Op8Qr9St0Uv1Wx2Yz3");

fn private() -> Private {
    let list = |names: &[&str]| names.iter().map(|name| name.to_string()).collect();
    Private {
        homes: list(&["/home/maria"]),
        user: list(&["maria"]),
        computer: list(&["attic-pc"]),
        logins: list(&["octo-maria"]),
        addresses: list(&["hub.sunflower.example"]),
        hives: list(&["sunflower"]),
        relays: list(&["sunflower", "night-shift", "night"]),
        repositories: list(&["acme/rocket"]),
    }
}

fn log(lines: &[&str]) -> String {
    let start = "2026-12-24T10:00:00.123456Z  INFO forager_core::service::runtime: ";
    lines
        .iter()
        .map(|line| format!("{start}{line}\n"))
        .collect()
}

fn facts(log: &str) -> Facts {
    Facts {
        system: vec!["Forager 1.2.3 (Flatpak)".into(), "Fedora Linux 45".into()],
        relays: Some(vec![
            RelayFact {
                name: "sunflower".into(),
                doing: "Idle (NO_WORK)".into(),
            },
            RelayFact {
                name: "night-shift".into(),
                doing: "Working".into(),
            },
        ]),
        log: log_entries(log),
        private: private(),
    }
}

/// What a relay is doing and the system facts go through the same removal as
/// the log: what is private in them never reaches the report.
#[test]
fn what_a_relay_is_doing_and_the_system_facts_are_taken_out() {
    let token = format!("ghp_{LETTERS}");
    let mut facts = facts(&log(&["Forager started"]));
    facts.system.push("built on attic-pc in /home/maria".into());
    facts.relays.as_mut().unwrap()[0].doing =
        format!("octo-maria on acme/rocket at hub.sunflower.example {token}");
    let report = report(&draft(Kind::Problem), Some(facts));
    assert!(
        report.contains(
            "- the relay of hive 1: [account removed] on repository 1 at [address removed] [secret removed]\n"
        ),
        "{report}"
    );
    assert!(
        report.contains("- built on [computer removed] in ~/[path removed]\n"),
        "{report}"
    );
}

/// Debian's name for its system, "Debian GNU/Linux", is shaped like a
/// repository with an owner: it stays, and neither word of it is taken for a
/// name that replaces its later uses.
#[test]
fn debians_system_name_is_not_a_repository() {
    let mut facts = facts(&log(&[
        "Forager started",
        "the relay lent to globex/engine runs on Linux",
    ]));
    facts.system.push("Debian GNU/Linux 12".into());
    let report = report(&draft(Kind::Problem), Some(facts));
    assert!(report.contains("- Debian GNU/Linux 12\n"), "{report}");
    assert!(
        report.contains("the relay lent to repository 2 runs on Linux\n"),
        "{report}"
    );
}

/// Debian's name for a testing system, "trixie/sid", is shaped like one too.
#[test]
fn debians_testing_name_is_not_a_repository_either() {
    let mut facts = facts(&log(&["Forager started"]));
    facts.system.push("Debian GNU/Linux trixie/sid".into());
    let report = report(&draft(Kind::Problem), Some(facts));
    assert!(report.contains("- Debian GNU/Linux trixie/sid\n"), "{report}");
}
