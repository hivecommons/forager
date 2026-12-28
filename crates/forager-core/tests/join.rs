//! Choosing and joining a hive, its model rules, and consent.

use forager_core::hive::fake::FakeHiveClient;
use forager_core::hive::hivectl::HivectlClient;
use forager_core::hive::http::parse_registry;
use forager_core::hive::{Admission, Hive, HiveError, HiveListing};
use forager_core::join::{
    self, check_hive_rules, hub_hives, join_hive, may_take_task, offered_models, ModelChoice,
    DEFAULT_TOOL, EFFORT_LEVELS,
};
use forager_core::Settings;
use std::path::{Path, PathBuf};
use std::process::Command;

const HUB: &str = "https://hub.example.com";

fn choice(model: &str, effort: &str) -> ModelChoice {
    ModelChoice {
        tool: DEFAULT_TOOL.into(),
        model: model.into(),
        effort: effort.into(),
    }
}

fn opus_only(client: &FakeHiveClient, model: &str, effort: &str, allowed: bool) {
    client.set_admission(
        "test-hive",
        DEFAULT_TOOL,
        model,
        effort,
        Admission {
            allowed,
            reason: (!allowed).then(|| "This hive accepts only Opus.".to_string()),
            accepted_models: vec!["opus".into()],
            min_effort: Some("high".into()),
            ..Admission::default()
        },
    );
}

// ── Consent ────────────────────────────────────────────────────────────────

#[test]
fn no_task_is_taken_before_consent() {
    let client = FakeHiveClient::new();
    opus_only(&client, "opus", "high", true);
    let mut settings = Settings::new();

    let err = may_take_task(&settings, &client, "test-hive", &choice("opus", "high")).unwrap_err();
    assert!(matches!(err, HiveError::ConsentRequired), "got {err:?}");

    settings.give_consent(1_798_000_000);
    may_take_task(&settings, &client, "test-hive", &choice("opus", "high")).unwrap();
}

#[test]
fn consent_is_checked_before_the_hive_is_asked() {
    let client = FakeHiveClient::new();
    client.set_fail("check_model", HiveError::HttpFailed("hive unreachable".into()));

    let err = may_take_task(&Settings::new(), &client, "test-hive", &choice("opus", "high")).unwrap_err();
    assert!(matches!(err, HiveError::ConsentRequired), "got {err:?}");
}

#[test]
fn consent_survives_saving_and_loading_settings() {
    let mut settings = Settings::new();
    settings.give_consent(1_798_000_000);
    let reloaded: Settings = serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
    assert!(join::require_consent(&reloaded).is_ok());
}

// ── The hive's rules ───────────────────────────────────────────────────────

#[test]
fn refused_model_shows_why_and_cannot_start() {
    let client = FakeHiveClient::new();
    opus_only(&client, "haiku", "high", false);

    let check = check_hive_rules(&client, "test-hive", &choice("haiku", "high")).unwrap();
    assert!(!check.can_start);
    assert_eq!(check.why.as_deref(), Some("This hive accepts only Opus."));
    assert_eq!(check.accepted_models, vec!["opus"]);
    assert_eq!(check.min_effort.as_deref(), Some("high"));

    let mut settings = Settings::new();
    settings.give_consent(1_798_000_000);
    let err = may_take_task(&settings, &client, "test-hive", &choice("haiku", "high")).unwrap_err();
    assert!(matches!(err, HiveError::ModelNotAccepted { .. }), "got {err:?}");
}

#[test]
fn effort_below_the_hive_minimum_cannot_start() {
    let client = FakeHiveClient::new();
    // The hive's check answers loosely; Forager still holds to its minimum.
    opus_only(&client, "opus", "medium", true);

    let check = check_hive_rules(&client, "test-hive", &choice("opus", "medium")).unwrap();
    assert!(!check.can_start);
    assert!(check.why.unwrap().contains("high"));
}

#[test]
fn a_hive_is_offered_only_the_claude_models_it_accepts_whatever_the_effort() {
    let client = FakeHiveClient::new();
    // The hive needs effort "max" and refuses every Haiku. Any other effort
    // is answered with a refusal, as a hive does below its minimum.
    for model in forager_core::tools::models_for("claude") {
        for effort in EFFORT_LEVELS {
            let allowed = effort == "max" && !model.contains("haiku");
            opus_only(&client, model, effort, allowed);
        }
    }

    let offer = offered_models(&client, "test-hive").unwrap();
    let accepted = [
        "claude-opus-5-6",
        "claude-sonnet-5-6",
        "claude-fable-5-2",
        "claude-opus-5-5",
        "claude-sonnet-5-5",
    ];
    assert_eq!(offer.models, accepted);
    assert!(offer.all_answered);
}

#[test]
fn a_hive_that_does_not_answer_is_offered_no_model_and_says_so() {
    let client = FakeHiveClient::new();
    client.set_fail("check_model", HiveError::HttpFailed("HTTP 429 Too Many Requests".into()));

    let offer = offered_models(&client, "test-hive").unwrap();
    assert!(offer.models.is_empty(), "{:?}", offer.models);
    assert!(!offer.all_answered);
}

// ── Listing and joining (fake hive) ────────────────────────────────────────

#[test]
fn hub_listing_has_description_open_work_and_joined_mark() {
    let client = FakeHiveClient::new();
    client.add_joined_externally("empty-hive", HUB);

    let hives = hub_hives(&client, HUB).unwrap();
    assert_eq!(hives.len(), 2);
    assert_eq!(hives[0].listing.name, "test-hive");
    assert_eq!(hives[0].listing.description.as_deref(), Some("A test hive"));
    assert_eq!(hives[0].listing.open_work, Some(5));
    assert!(!hives[0].joined);
    assert!(hives[1].joined);
}

#[test]
fn joining_adds_the_hive_to_the_joined_list() {
    let client = FakeHiveClient::new();
    let joined = join_hive(&client, HUB, "test-hive").unwrap();
    assert_eq!(joined.hive_name, "test-hive");
    assert!(client.joined_hives().unwrap().iter().any(|j| j.name == "test-hive"));
}

#[test]
fn joining_a_hive_hivectl_already_has_reuses_its_profile() {
    let client = FakeHiveClient::new();
    client.add_joined_externally("test-hive", "wss://test-hive.example/contribute");

    let joined = join_hive(&client, "https://test-hive.example", "test-hive").unwrap();
    assert_eq!(client.join_calls(), 0);
    assert_eq!(joined.hub_url, "wss://test-hive.example/contribute");
    assert_eq!(joined.open_work_count, 5);
}

#[test]
fn a_profile_of_the_same_name_on_another_hub_is_not_used() {
    let client = FakeHiveClient::new();
    client.add_joined_externally("test-hive", "wss://elsewhere.example/contribute");

    let err = join_hive(&client, "https://test-hive.example", "test-hive").unwrap_err();
    assert!(err.to_string().contains("elsewhere.example"), "{err}");
    assert_eq!(client.join_calls(), 0);
    assert!(!hub_hives(&client, "https://test-hive.example").unwrap()[0].joined);
}

fn bluefin_listing() -> HiveListing {
    HiveListing {
        name: "bluefin".into(),
        hub_url: Some("wss://bluefin.example/contribute".into()),
        ..HiveListing::default()
    }
}

#[test]
fn a_profile_on_the_same_hub_under_another_name_counts_as_joined() {
    let client = FakeHiveClient::new();
    client.set_hives(vec![bluefin_listing()]);
    client.add_joined_externally("hosted-bluefin-nmq5", "https://bluefin.example");

    let hives = hub_hives(&client, HUB).unwrap();
    assert!(hives[0].joined);
}

#[test]
fn joining_a_hive_under_another_profile_name_runs_no_hives_add() {
    let client = FakeHiveClient::new();
    client.set_hives(vec![bluefin_listing()]);
    client.add_joined_externally("hosted-bluefin-nmq5", "https://bluefin.example");

    let joined = join_hive(&client, HUB, "bluefin").unwrap();
    assert_eq!(client.join_calls(), 0);
    assert_eq!(joined.hive_name, "hosted-bluefin-nmq5");
}

/// The window joins a hive picked from a hub's list with two addresses: the
/// hub the list came from, and the hive's own address. Only the hub answers
/// for the list; the hive's address does not.
#[test]
fn joining_from_a_hub_list_under_another_profile_name_runs_no_hives_add() {
    const BLUEFIN: &str = "wss://bluefin.example/contribute";

    // A hive hivectl does not have yet is registered at its own address.
    let client = FakeHiveClient::new();
    client.set_hives(vec![bluefin_listing()]);
    client.set_listing_hub(HUB);
    let joined = join::join_hive_at(&client, HUB, Some(BLUEFIN), "bluefin").unwrap();
    assert_eq!(client.join_calls(), 1);
    assert_eq!(joined.hub_url, BLUEFIN);

    // A hive hivectl already has, under a name of its own, is used as it is.
    let client = FakeHiveClient::new();
    client.set_hives(vec![bluefin_listing()]);
    client.set_listing_hub(HUB);
    client.add_joined_externally("hosted-bluefin-nmq5", "https://bluefin.example");
    let joined = join::join_hive_at(&client, HUB, Some(BLUEFIN), "bluefin").unwrap();
    assert_eq!(client.join_calls(), 0, "hives add was run for a hive hivectl already has");
    assert_eq!(joined.hive_name, "hosted-bluefin-nmq5");
}

/// The hub lists the bluefin hive at `hosted-projectbluefin-common-nmq5`. It
/// also answers at the address made from its id, where it was joined before.
const BY_ID: &str = "wss://hosted-projectbluefin-knuckle-gjvq.hive.hivecommons.dev/contribute";

/// The hub's saved list, with `change` made to the bluefin hive's entry.
fn registry_with(change: impl Fn(&mut serde_json::Value)) -> Vec<HiveListing> {
    let saved = include_str!("hive_fixtures/hub_registry.json");
    let mut registry: serde_json::Value = serde_json::from_str(saved).unwrap();
    let hives = registry["hives"].as_array_mut().unwrap();
    change(hives.iter_mut().find(|h| h["projectName"] == "bluefin").unwrap());
    parse_registry(&registry).unwrap()
}

#[test]
fn a_hive_joined_at_the_address_of_its_id_is_the_listed_one() {
    let client = FakeHiveClient::new();
    client.set_hives(registry_with(|_| {}));
    client.add_joined_externally("knuckle", BY_ID);

    let hives = hub_hives(&client, HUB).unwrap();
    let joined: Vec<_> = hives.iter().filter(|h| h.joined).collect();
    assert_eq!(joined.len(), 1, "hives shown as joined");
    assert_eq!(joined[0].listing.title.as_deref(), Some("bluefin"));
    // The pages compare addresses, so the hive has the one it is saved with.
    assert_eq!(joined[0].listing.hub_url.as_deref(), Some(BY_ID));

    // "Work for bluefin" in the hub's list chooses it and joins nothing.
    let chosen = join::join_hive_at(&client, HUB, Some(BY_ID), "bluefin").unwrap();
    assert_eq!((chosen.hive_name.as_str(), chosen.hub_url.as_str()), ("knuckle", BY_ID));
    assert_eq!(client.join_calls(), 0);
}

#[test]
fn the_address_a_hive_is_listed_at_goes_before_the_one_of_its_id() {
    const LISTED: &str = "wss://hosted-projectbluefin-common-nmq5.hive.hivecommons.dev/contribute";
    let client = FakeHiveClient::new();
    client.set_hives(registry_with(|_| {}));
    client.add_joined_externally("knuckle", BY_ID);
    client.add_joined_externally("bluefin", LISTED);

    let hives = hub_hives(&client, HUB).unwrap();
    let joined: Vec<_> = hives.iter().filter(|h| h.joined).collect();
    assert_eq!(joined.len(), 1, "hives shown as joined");
    assert_eq!(joined[0].listing.hub_url.as_deref(), Some(LISTED));
}

/// The owner of a self-hosted hive chooses its id, so that proves nothing. An
/// id with a dot or a slash would name a host on another domain.
#[test]
fn an_id_that_proves_nothing_is_not_an_address() {
    let elsewhere = "wss://bees.example/contribute";
    for (key, value, profile) in [
        ("hiveType", "self-hosted", BY_ID),
        ("id", "bees.example/x", elsewhere),
        ("id", "bees.example", "wss://bees.example.hive.hivecommons.dev/contribute"),
    ] {
        let client = FakeHiveClient::new();
        client.set_hives(registry_with(|hive| hive[key] = value.into()));
        client.add_joined_externally("knuckle", profile);
        let hives = hub_hives(&client, HUB).unwrap();
        assert!(hives.iter().all(|h| !h.joined), "{key} {value}");
    }
}

/// Another hive that is listed at the address of an id is the one there.
#[test]
fn an_address_in_the_list_is_the_hive_listed_there() {
    let console = "wss://hosted-kubestellar-hive-ojv6.hive.hivecommons.dev/contribute";
    let client = FakeHiveClient::new();
    client.set_hives(registry_with(|hive| hive["id"] = "hosted-kubestellar-hive-ojv6".into()));
    client.add_joined_externally("hivecommons", console);
    let hives = hub_hives(&client, HUB).unwrap();
    let joined: Vec<_> = hives.iter().filter(|h| h.joined).map(|h| h.listing.name.as_str()).collect();
    assert_eq!(joined, ["hivecommons-hive"]);
}

#[test]
fn a_profile_on_a_shared_hub_is_matched_by_name() {
    let client = FakeHiveClient::new();
    client.add_joined_externally("other-name", HUB);
    // Both fake listings share the hub, so a different name is a different hive.
    assert!(hub_hives(&client, HUB).unwrap().iter().all(|h| !h.joined));
}

/// "Work for" in the list of your hives sends a hive's own name and address.
#[test]
fn two_profiles_at_one_address_are_each_chosen_by_name() {
    let client = FakeHiveClient::new();
    client.set_hives(vec![]);
    let address = "wss://hive.garden.example/contribute";
    client.add_joined_externally("garden", address);
    client.add_joined_externally("garden-two", address);
    for name in ["garden-two", "garden"] {
        let chosen = join::join_hive_at(&client, address, Some(address), name).unwrap();
        assert_eq!((chosen.hive_name.as_str(), chosen.hub_url.as_str()), (name, address));
    }
    assert_eq!(client.join_calls(), 0, "hives add was run for a hive hivectl already has");
}

#[test]
fn a_hive_name_that_looks_like_an_option_is_refused() {
    let client = FakeHiveClient::new();
    assert!(join_hive(&client, HUB, "--hub").is_err());
    assert_eq!(client.join_calls(), 0);
}

#[test]
fn join_failure_is_reported() {
    let client = FakeHiveClient::new();
    client.set_fail(
        "join",
        HiveError::HivectlFailed { command: "hivectl hives add".into(), code: 3, stderr: "not signed in".into() },
    );
    assert!(join_hive(&client, HUB, "test-hive").is_err());
}

// ── Joining through a real hivectl process ─────────────────────────────────

/// A stand-in for hivectl that keeps profiles in a file, answering the
/// commands Forager runs the way hivectl does: `hives add <name> --hub <url>`
/// prints text, `hives list -o json` prints an array of profile rows, or,
/// with no profiles yet, says so and exits 1.
fn stand_in_hivectl(dir: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;

    let store = dir.join("profiles");
    let script = dir.join("hivectl");
    let body = format!(
        r#"#!/bin/sh
store='{store}'
touch "$store"
if [ "$1" = version ]; then echo '{{"success":true,"data":{{"version":"6.4.0"}}}}'; exit 0; fi
if [ "$1" = hives ] && [ "$2" = add ]; then
  if grep -q "^$3 " "$store"; then echo "a hive profile named $3 already exists" >&2; exit 2; fi
  echo "$3 $5" >> "$store"; echo "Added hive $3"; exit 0
fi
if [ "$1" = hives ] && [ "$2" = remove ]; then
  grep -v "^$3 " "$store" > "$store.new"; mv "$store.new" "$store"; exit 0
fi
if [ "$1" = hives ] && [ "$2" = list ]; then
  if [ ! -s "$store" ]; then
    echo "Error: no hives configured yet — run 'hivectl hives add <name> --hub <url>'" >&2; exit 1
  fi
  printf '['; sep=''
  while read -r name hub; do
    printf '%s{{"scope":"all","disabled":false,"name":"%s","hub":"%s","active":false}}' "$sep" "$name" "$hub"; sep=','
  done < "$store"
  printf ']\n'; exit 0
fi
echo "unknown command: $*" >&2; exit 1
"#,
        store = store.display()
    );
    std::fs::write(&script, body).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    script
}

fn scratch_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("forager-join-{}-{}", name, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn hivectl_client(script: &Path) -> HivectlClient {
    // Another test thread forking while this script was open for writing
    // makes exec fail briefly with "text file busy"; try again.
    for _ in 0..20 {
        if let Ok(client) = HivectlClient::new(Some(script.display().to_string())) {
            return client;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    panic!("stand-in hivectl did not start");
}

#[test]
fn a_lazy_client_joins_after_hivectl_becomes_available() {
    let dir = tempfile::tempdir().unwrap();
    let client = HivectlClient::lazy(Some(dir.path().join("hivectl").display().to_string()));

    assert!(matches!(
        join_hive(&client, HUB, "test-hive"),
        Err(HiveError::HivectlNotFound(_))
    ));

    // Probe the fixture once it is installed before retrying with the original client.
    hivectl_client(&stand_in_hivectl(dir.path()));
    let joined = join_hive(&client, HUB, "test-hive").unwrap();

    assert_eq!(joined.hive_name, "test-hive");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("profiles")).unwrap(),
        format!("test-hive {HUB}\n")
    );
}

#[test]
fn joins_are_shared_with_hivectl_both_ways() {
    let dir = scratch_dir("shared");
    let script = stand_in_hivectl(&dir);
    let client = hivectl_client(&script);
    let hivectl = |args: &[&str]| {
        let out = Command::new(&script).args(args).output().unwrap();
        assert!(out.status.success(), "hivectl {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap()
    };

    // A first-time contributor: hivectl has no profiles and says so.
    assert!(Command::new(&script).args(["hives", "list", "-o", "json"]).output().unwrap().status.code() == Some(1));
    assert!(client.joined_hives().unwrap().is_empty());

    // Joined in Forager: hivectl's own list shows it.
    let joined = join_hive(&client, "wss://bees.example/contribute", "bees").unwrap();
    assert_eq!(joined.hive_name, "bees");
    let listed = hivectl(&["hives", "list", "-o", "json"]);
    assert!(listed.contains(r#""name":"bees""#), "hivectl list: {listed}");

    // Added and removed with hivectl: Forager's list follows.
    hivectl(&["hives", "add", "wasps", "--hub", "wss://wasps.example/contribute"]);
    let names: Vec<String> = client.joined_hives().unwrap().into_iter().map(|j| j.name).collect();
    assert_eq!(names, vec!["bees", "wasps"]);

    hivectl(&["hives", "remove", "bees"]);
    let names: Vec<String> = client.joined_hives().unwrap().into_iter().map(|j| j.name).collect();
    assert_eq!(names, vec!["wasps"]);

    // Joining again what hivectl already has does not add it twice.
    join_hive(&client, "wss://wasps.example/contribute", "wasps").unwrap();
    assert_eq!(client.joined_hives().unwrap().len(), 1);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_failed_hivectl_join_shows_its_reason() {
    let dir = scratch_dir("failed");
    let script = stand_in_hivectl(&dir);
    let client = hivectl_client(&script);
    // Bypass the joined-list shortcut by joining through the client directly.
    client.join("wss://bees.example/contribute", "bees").unwrap();
    match client.join("wss://bees.example/contribute", "bees") {
        Err(HiveError::HivectlFailed { stderr, code, .. }) => {
            assert_eq!(code, 2);
            assert!(stderr.contains("already exists"));
        }
        other => panic!("expected a hivectl failure, got {other:?}"),
    }
    let _ = std::fs::remove_dir_all(&dir);
}
