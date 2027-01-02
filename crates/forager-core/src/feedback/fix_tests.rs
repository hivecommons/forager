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
        system: vec!["Forager 1.2.3 (browser)".into(), "Fedora Linux 45".into()],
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

/// The report on `lines`, when nobody knows a hive or a relay any more.
fn report_later(lines: &[&str]) -> String {
    let mut facts = facts(&log(lines));
    facts.relays = Some(vec![]);
    report(&draft(Kind::Problem), Some(facts))
}

/// Each line Forager's log has with the name of a relay that is not the hive's
/// own. A relay that was removed since is known from its line only.
#[test]
fn the_name_of_a_relay_that_is_gone_is_taken_out_of_every_line() {
    let mut kept = Vec::new();
    for line in [
        "relay acme-merger: found running, supervised again",
        "stopped the relay acme-merger, found running: HIVE_TOO_OLD",
        "could not stop the relay acme-merger that was quit: timed out",
        "stopping the relay running for acme-merger: only one relay is supervised",
        "could not stop the relay for acme-merger: timed out",
        "could not read the relay status for acme-merger: timed out",
        "relay start of acme-merger: refused, NO_HIVE",
        "relay stop of acme-merger: done",
        "lending of acme-merger: mode Idle, reason NO_WORK",
        "Cannot read the relay acme-merger's status: timed out",
        "Checking the relay acme-merger failed: timed out",
        "Cannot pause the relay acme-merger: timed out",
        "Cannot continue the paused task on acme-merger: timed out",
        "Cannot let the relay acme-merger take work again: timed out",
        "Releasing the relay acme-merger's drain failed: timed out",
    ] {
        let report = report_later(&[line]);
        let shown = line.replace("acme-merger", "relay 3");
        if !report.contains(&format!("INFO  {shown}\n")) {
            kept.push(line);
        }
    }
    assert!(kept.is_empty(), "the name stays in: {kept:#?}");
}

/// A computer at home often has a name without a dot. An error has it once
/// more after the address, alone.
#[test]
fn the_plain_name_of_a_server_is_taken_out() {
    let mut facts = facts(&log(&[
        "Checking the relay failed: Get \"http://beelink:3001/api\": dial tcp: lookup beelink on 127.0.0.53:53: no such host",
        "Checking the relay failed: x509: certificate is valid for router.lan, not beelink",
        "could not join the hive: Get \"http://closet-nas:3001/api\": dial tcp: lookup closet-nas: no such host",
        "failed to lookup address information: the address is wrong",
        "relay start: refused by http://hive:3001 on http://localhost:3001",
    ]));
    // The hive that was joined. The other address is in the log only.
    facts.private.addresses.push("beelink:3001".into());
    let report = report(&draft(Kind::Problem), Some(facts));
    for line in [
        "INFO  Checking the relay failed: Get \"[address removed]\": dial tcp: lookup [address removed] on [address removed]: no such host\n",
        "INFO  Checking the relay failed: x509: certificate is valid for [address removed], not [address removed]\n",
        "INFO  could not join the hive: Get \"[address removed]\": dial tcp: lookup [address removed]: no such host\n",
        "INFO  failed to lookup address information: the address is wrong\n",
        "INFO  relay start: refused by [address removed] on [address removed]\n",
    ] {
        assert!(report.contains(line), "no {line:?} in {report}");
    }
}

/// A hive called "work" does not change the reason code `NO_WORK`. Its name
/// goes from every other place.
#[test]
fn a_name_is_not_taken_out_of_a_reason_code() {
    let mut facts = facts(&log(&[
        "lending of work: mode Idle, reason NO_WORK",
        "cannot open work_backup or WORK",
    ]));
    facts.private.hives.push("work".into());
    let report = report(&draft(Kind::Problem), Some(facts));
    for line in [
        "- the relay of hive 1: Idle (NO_WORK)\n",
        "INFO  lending of hive 2: mode Idle, reason NO_WORK\n",
        "INFO  cannot open hive 2_backup or hive 2\n",
    ] {
        assert!(report.contains(line), "no {line:?} in {report}");
    }
}

/// hivectl names a hive after its server when nobody chose a name. It is a
/// hive's name then, and stays when the contributor wants names in the report.
#[test]
fn a_hive_called_like_its_server_is_named_as_a_hive() {
    let lines = log(&[
        "lending of beelink: mode Working",
        "Checking the relay failed: Get \"http://beelink:3001/api\": dial tcp: lookup beelink: no such host",
    ]);
    for (names, hive) in [(false, "hive 2"), (true, "beelink")] {
        let mut facts = facts(&lines);
        facts.private.hives.push("beelink".into());
        facts.private.addresses.push("beelink:3001".into());
        let draft = Draft { names, ..draft(Kind::Problem) };
        let report = report(&draft, Some(facts));
        for line in [
            format!("INFO  lending of {hive}: mode Working\n"),
            format!("Get \"[address removed]\": dial tcp: lookup {hive}: no such host\n"),
        ] {
            assert!(report.contains(&line), "no {line:?} in {report}");
        }
    }
}
