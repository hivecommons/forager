//! The secrets are made up and are never printed; a failing assertion names
//! the kind.

use super::facts::{log_entries, Facts, RelayFact};
use super::remove::Private;
use super::*;

const LETTERS: &str = concat!("Ab1Cd2Ef3Gh4Ij5Kl6", "Mn7Op8Qr9St0Uv1Wx2Yz3");

pub(super) fn draft(kind: Kind) -> Draft {
    Draft {
        kind,
        first: "The relay stopped.".into(),
        second: "It keeps going.".into(),
        page: "Relays".into(),
        diagnostics: true,
        names: false,
    }
}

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

/// The report's line with `line` in the log.
fn shown(line: &str) -> String {
    let report = report(&draft(Kind::Problem), Some(facts(&log(&[line]))));
    let found = report
        .lines()
        .find_map(|line| line.strip_prefix("2026-12-24 10:00:00 INFO  "));
    found.expect("the line is in the report").to_string()
}

#[test]
fn every_kind_says_what_it_is_in_its_first_line() {
    let first = |kind| {
        report(&draft(kind), None)
            .lines()
            .next()
            .unwrap_or("")
            .to_string()
    };
    assert_eq!(first(Kind::Problem), "**A problem.**");
    assert_eq!(first(Kind::Idea), "**An idea.**");
    assert_eq!(
        first(Kind::Design),
        "**Design request. Needs an approved mock-up before any code.**"
    );
}

#[test]
fn a_report_has_the_answers_and_only_a_design_has_the_page() {
    let design = report(&draft(Kind::Design), None);
    assert_eq!(
        design,
        "**Design request. Needs an approved mock-up before any code.**\n\n## Page\nRelays\n\n\
         ## What is hard to see, find or use\nThe relay stopped.\n\n\
         ## What I would like instead\nIt keeps going.\n\nSent from Forager\n"
    );
    let problem = report(&draft(Kind::Problem), None);
    assert!(!problem.contains("## Page"), "{problem}");
    assert!(!problem.contains("## Diagnostics"), "{problem}");
}

#[test]
fn the_diagnostics_have_the_facts_and_the_log() {
    let report = report(
        &draft(Kind::Problem),
        Some(facts(&log(&["Forager started"]))),
    );
    assert!(
        report.ends_with(
            "\n## Diagnostics\n- Forager 1.2.3 (Flatpak)\n- Fedora Linux 45\n\
             - the relay of hive 1: Idle (NO_WORK)\n- relay 1: Working\n\n\
             The last 1 lines of Forager's log (times in UTC).\n```text\n\
             2026-12-24 10:00:00 INFO  Forager started\n```\n\nSent from Forager\n"
        ),
        "{report}"
    );
}

/// Every kind of secret and name at once, in the log, in the system facts and
/// in what the service says of a relay.
#[test]
fn no_secret_and_no_name_reaches_the_report() {
    let kinds: Vec<(&str, String)> = vec![
        ("GitHub token", format!("ghp_{LETTERS}")),
        ("GitHub app token", format!("ghs_{LETTERS}")),
        (
            "GitHub fine-grained token",
            format!("github_pat_{LETTERS}_{LETTERS}"),
        ),
        ("short GitHub token", format!("gho_{}", &LETTERS[..10])),
        ("Anthropic key", format!("sk-ant-api03-{LETTERS}-{LETTERS}")),
        ("OpenAI key", format!("sk-proj-{LETTERS}")),
        ("Google key", format!("AIza{LETTERS}")),
        ("Google access token", format!("ya29.{LETTERS}")),
        ("Google refresh token", format!("1//0{LETTERS}")),
        ("Google client secret", format!("GOCSPX-{LETTERS}")),
        ("JWT", format!("eyJhbGciOi.eyJ{LETTERS}.{LETTERS}")),
        ("long random string", LETTERS.to_string()),
        ("hexadecimal digest", "0123456789abcdef".repeat(4)),
        ("e-mail address", "maria.lopez@post.example".into()),
        (
            "address with a password",
            concat!("https://maria:hunter2", "@git.example/x").into(),
        ),
        (
            "hive address",
            "https://hub.sunflower.example/api/contribute?x=1".into(),
        ),
        ("bare hub", "hub.sunflower.example:8443".into()),
        ("unknown server", "build7.corp.example".into()),
        ("IPv4 address", "192.168.17.23:9000".into()),
        ("IPv6 address", "[fd12:3456:789a::17]:443".into()),
        ("home folder", "/home/maria/Documents/plan.txt".into()),
        ("other home folder", "/var/home/pedro/work".into()),
        ("mounted disk", "/run/media/maria/BACKUP".into()),
        ("user name", "maria".into()),
        ("computer", "attic-pc".into()),
        ("GitHub login", "octo-maria".into()),
        ("mention", "@someone-else".into()),
        ("hive", "sunflower".into()),
        ("relay", "night-shift".into()),
        ("repository", "acme/rocket".into()),
        (
            "task link",
            "https://github.com/acme/rocket/issues/77".into(),
        ),
        ("unknown repository", "globex/engine".into()),
        ("device code", concat!("WDJB", "-MJHT").into()),
    ];
    let mut lines: Vec<String> = kinds
        .iter()
        .map(|(_, secret)| format!("before {secret} after"))
        .collect();
    lines.extend(
        kinds
            .iter()
            .map(|(_, secret)| format!("({secret}), \"{secret}\": '{secret}'.")),
    );
    let named = [
        ("bearer header", "Authorization: Bearer ", "abcdef-secret"),
        ("bearer alone", "sent bearer ", "abcdefsecret"),
        ("name=value", "HIVE_TOKEN=", "open-sesame"),
        ("password", "password: ", "letmein"),
        ("JSON", "{\"client_secret\": \"", "two words\"}"),
        ("option", "hivectl login --token ", "swordfish"),
        ("query", "callback?access_token=", "tulip&x=1"),
        (
            "private key",
            "-----BEGIN OPENSSH PRIVATE KEY----- ",
            "b3BlbnNzaA",
        ),
    ];
    lines.extend(
        named
            .iter()
            .map(|(_, name, value)| format!("{name}{value}")),
    );
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let mut facts = facts(&log(&lines));
    for (_, secret) in &kinds {
        facts.system.push(secret.clone());
        facts.relays.as_mut().unwrap().push(RelayFact {
            name: secret.clone(),
            doing: secret.clone(),
        });
    }

    let report = report(&draft(Kind::Problem), Some(facts)).to_lowercase();
    assert!(
        report.contains("before [secret removed] after"),
        "the log is not there"
    );
    for (kind, secret) in &kinds {
        assert!(
            !report.contains(&secret.to_lowercase()),
            "the report has the {kind}"
        );
    }
    for (kind, _, value) in named {
        assert!(
            !report.contains(&value.to_lowercase()),
            "the report has the value of: {kind}"
        );
    }
    let parts = [
        "maria",
        "pedro",
        "lopez",
        "hunter2",
        "example",
        "sunflower",
        "night",
        "attic",
        "octo",
        "acme",
        "rocket",
        "globex",
        "engine",
        "backup",
        "documents",
        "someone",
        "192.168",
        "fd12",
        "0123456789",
    ];
    for part in parts {
        assert!(
            !report.contains(part),
            "the report has a part of a secret: {part}"
        );
    }
    assert!(
        !report.contains(&LETTERS[..10].to_lowercase()),
        "the report has the start of a token"
    );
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

#[test]
fn a_name_has_the_same_number_everywhere() {
    let log = log(&[
        "relay start of night-shift: asked for, model claude-opus-5-5, effort high",
        "lending of sunflower: mode Idle",
        "relay stop of old-one: asked for by Forager because its service is ending, a task it holds is handed back",
        "relay stop of old-one: done by Forager, it was left running when Forager was quit",
        "relay start of new-one: refused, RELAY_EXISTS",
        "Checking the relay Night-Shift failed",
        "relay stop of old-one: again",
        "task https://github.com/globex/engine/pull/9 done in globex/engine",
    ]);
    let report = report(&draft(Kind::Problem), Some(facts(&log)));
    for line in [
        "- relay 1: Working",
        "INFO  relay start of relay 1: asked for, model claude-opus-5-5, effort high",
        "INFO  lending of hive 1: mode Idle",
        "INFO  relay stop of relay 3: asked for by Forager because its service is ending, a task it holds is handed back",
        "INFO  relay stop of relay 3: done by Forager, it was left running when Forager was quit",
        "INFO  relay start of relay 4: refused, RELAY_EXISTS",
        "INFO  Checking the relay relay 1 failed",
        "INFO  relay stop of relay 3: again",
        "INFO  task repository 2 # 9 done in repository 2",
    ] {
        assert!(report.contains(line), "no {line:?} in {report}");
    }
}

/// A number inside an address or a program's name would say what it stands
/// for: "io.github.hivecommons.hive 2" is a hive called "Forager".
#[test]
fn a_name_is_not_numbered_inside_a_longer_one() {
    let mut facts = facts(&log(&[
        "lookup sunflower.garden: no such host",
        "cannot write /home/maria/.var/app/io.github.hivecommons.Forager/config/forager/settings.json",
        "io.github.hivecommons.Forager did not answer",
    ]));
    facts.private.hives.push("Forager".into());
    let report = report(&draft(Kind::Problem), Some(facts));
    for line in [
        "INFO  lookup [address removed]: no such host\n",
        "INFO  cannot write ~/.var/app/io.github.hivecommons.Forager/config/",
        "INFO  io.github.hivecommons.Forager did not answer\n",
    ] {
        assert!(report.contains(line), "no {line:?} in {report}");
    }
}

#[test]
fn with_names_on_only_the_names_stay() {
    let token = format!("ghp_{LETTERS}");
    let line = format!(
        "relay start of night-shift: acme/rocket for octo-maria at hub.sunflower.example {token}"
    );
    let draft = Draft {
        names: true,
        ..draft(Kind::Problem)
    };
    let report = report(&draft, Some(facts(&log(&[&line]))));
    assert!(report.contains("- night-shift: Working"));
    assert!(report.contains("- sunflower: Idle (NO_WORK)"));
    assert!(report.contains(
        "relay start of night-shift: acme/rocket for [account removed] at [address removed] [secret removed]\n"
    ));
}

#[test]
fn useful_lines_stay_readable() {
    for line in [
        "lending: mode Working, reason QUOTA_RESERVE_REACHED",
        "relay start: asked for, model claude-opus-5-5, effort high",
        "relay start: failed, RELAY_START_FAILED",
        "relay stop: asked for by Forager because it works for a hive that is not the chosen one, a task it holds is handed back",
        "relay stop: done, it was no longer running",
        "relay stop: done by Forager, QUOTA_RESERVE_REACHED",
        "Forager 0.14.2 started, model claude-opus-5-5, effort high",
        "https://api.github.com/repos/hivecommons/forager/releases/latest",
        "org.freedesktop.Notifications did not answer",
        "exit code: 125, after 30s",
        "Checking the relay failed: timed out",
        "Cannot pause the relay: timed out",
        "Cannot let the relay take work again: timed out",
        "Releasing the relay's drain failed: timed out",
    ] {
        assert_eq!(shown(line), line);
    }
    assert_eq!(
        shown("read /home/maria/.config/forager/settings.json"),
        "read ~/.config/forager/settings.json"
    );
    assert_eq!(
        shown("ran /home/maria/.local/bin/hivectl"),
        "ran ~/.local/bin/hivectl"
    );
}

#[test]
fn the_log_notifies_nobody_and_links_nothing() {
    let line = shown("see #123 and GH-45, thanks @someone");
    assert_eq!(line, "see # 123 and GH 45, thanks [account removed]");
}

#[test]
fn backticks_in_the_log_cannot_end_its_fence() {
    let report = report(&draft(Kind::Problem), Some(facts(&log(&["a ````` b"]))));
    assert!(report.contains("\n``````text\n"), "{report}");
    assert!(report.contains("\n``````\n"), "{report}");
}

#[test]
fn characters_nobody_sees_hide_no_token() {
    let hidden = format!("x ghp_\u{200b}{LETTERS} \u{1b}[31mghp_\u{1b}[0m{LETTERS}");
    assert!(
        !shown(&hidden).contains(&LETTERS[..8]),
        "a hidden character kept a token"
    );
}

#[test]
fn another_programs_output_is_left_out() {
    let log =
        log(&["hivectl command failed: hivectl version, stderr: one"]) + "two is private\nthree\n";
    let report = report(&draft(Kind::Problem), Some(facts(&log)));
    assert!(
        report.contains("stderr: one [2 more lines of output left out]\n"),
        "{report}"
    );
    assert!(!report.contains("two is private"), "{report}");
}

#[test]
fn a_long_log_loses_its_oldest_lines_and_says_so() {
    let lines: Vec<String> = (0..200)
        .map(|n| format!("line {n} {}", "word ".repeat(100)))
        .collect();
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let mut long = draft(Kind::Problem);
    long.first = "x ".repeat(5_000);
    let report = report(&long, Some(facts(&log(&lines))));
    assert!(
        report.chars().count() <= 64_000,
        "{} characters",
        report.chars().count()
    );
    assert!(report.contains("line 199 "), "the newest line is missing");
    assert!(!report.contains("line 0 "), "the oldest line is there");
    let kept = report.matches("INFO  line ").count();
    assert!(kept > 100, "only {kept} lines are left");
    let note = format!(
        "The last {kept} lines of Forager's log (times in UTC). {} older ones were left out to fit.",
        200 - kept
    );
    assert!(report.contains(&note), "{note:?} is missing");
}

#[test]
fn a_token_typed_by_mistake_is_taken_out_and_the_rest_stays() {
    let mut typed = draft(Kind::Problem);
    typed.first = format!("I am @someone, see #12.\r\nIt printed ghp_{LETTERS} twice");
    let report = report(&typed, None);
    assert!(report.contains("I am @someone, see #12.\nIt printed [secret removed] twice"));
}

#[test]
fn the_newest_lines_of_the_newest_files_are_read() {
    let dir = tempfile::tempdir().unwrap();
    let file = |day: &str, from: usize, to: usize| {
        let lines: Vec<String> = (from..to).map(|n| format!("n{n}")).collect();
        let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
        std::fs::write(dir.path().join(format!("forager.log.{day}")), log(&lines)).unwrap();
    };
    file("2026-12-22", 0, 50);
    file("2026-12-23", 50, 200);
    file("2026-12-24", 200, 300);
    std::fs::write(dir.path().join("notes.txt"), log(&["not a log"])).unwrap();
    let entries = facts::read_log(dir.path());
    assert_eq!(entries.len(), LOG_LINES);
    assert_eq!(entries[0].text, "n100");
    assert_eq!(entries[199].text, "n299");
    assert!(facts::read_log(&dir.path().join("none")).is_empty());
}
