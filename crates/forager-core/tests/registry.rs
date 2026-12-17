//! The public hive list: a hub's `GET /api/registry` (issue #72).
//!
//! `hive_fixtures/hub_registry.json` is a real answer from
//! `https://hive.hivecommons.dev/api/registry`, saved on 2026-12-17. Every
//! entry and every field Forager reads is as the hub sent it. To keep the
//! file small, the large per-hive history and activity fields
//! (`issueHistory`, `prHistory`, `repoActivity`, `leaderboard`, `agents`,
//! `evidence`) and the `owner` account id were removed.

use forager_core::hive::http::{one_line, parse_hub_listing, parse_registry};
use serde_json::Value;

const REGISTRY: &str = include_str!("hive_fixtures/hub_registry.json");

fn registry() -> Value {
    serde_json::from_str(REGISTRY).expect("the saved registry is JSON")
}

fn entry_mut<'a>(registry: &'a mut Value, name: &str) -> &'a mut Value {
    registry["hives"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|e| e["name"] == name)
        .unwrap_or_else(|| panic!("{name} is not in the saved registry"))
}

#[test]
fn every_public_hive_in_the_registry_is_listed() {
    let hives = parse_registry(&registry()).unwrap();
    assert_eq!(hives.len(), 25);

    let names: Vec<&str> = hives.iter().map(|h| h.name.as_str()).collect();
    for name in ["ibm-docling", "hivecommons-hive", "open-horizon-lf-j", "open-horizon-lf", "nerdswhofish-services"] {
        assert!(names.contains(&name), "{name} missing from {names:?}");
    }
    let mut unique = names.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), names.len(), "profile names repeat: {names:?}");
}

#[test]
fn a_registry_entry_gives_name_repository_online_state_and_open_work() {
    let hives = parse_registry(&registry()).unwrap();
    let docling = hives.iter().find(|h| h.name == "ibm-docling").unwrap();

    assert_eq!(docling.title.as_deref(), Some("IBM docling"));
    assert_eq!(docling.repository.as_deref(), Some("docling-project/docling-pipelines"));
    assert_eq!(docling.org.as_deref(), Some("docling-project"));
    assert_eq!(docling.online, Some(true));
    // actionableIssues 30 + actionablePRs 32
    assert_eq!(docling.open_work, Some(62));
    assert!(docling.needs_access, "a hosted hive asks for access first");
    // The registry has no description field yet.
    assert_eq!(docling.description, None);
}

#[test]
fn joining_registers_with_the_hives_own_contributor_hub() {
    let hives = parse_registry(&registry()).unwrap();
    let docling = hives.iter().find(|h| h.name == "ibm-docling").unwrap();
    assert_eq!(
        docling.hub_url.as_deref(),
        Some("wss://availableslotlke648397260827-9eks-wc4j.lke.hive.hivecommons.dev/contribute")
    );

    let self_hosted = hives.iter().find(|h| h.name == "nerdswhofish-services").unwrap();
    assert_eq!(self_hosted.hub_url.as_deref(), Some("wss://hive.stout.zone/contribute"));
    assert_eq!(self_hosted.title, None, "this entry has no projectName");
    assert!(!self_hosted.needs_access, "a self-hosted hive is joined directly");
}

#[test]
fn offline_hives_are_marked_offline() {
    let mut registry = registry();
    entry_mut(&mut registry, "spiculedata/saiku")["online"] = Value::Bool(false);
    let hives = parse_registry(&registry).unwrap();
    assert_eq!(hives.iter().find(|h| h.name == "saiku").unwrap().online, Some(false));
    assert_eq!(hives.iter().find(|h| h.name == "bluefin").unwrap().online, Some(true));
}

#[test]
fn hives_that_are_not_public_are_left_out() {
    let mut registry = registry();
    entry_mut(&mut registry, "spiculedata/saiku")["isPublic"] = Value::Bool(false);
    let hives = parse_registry(&registry).unwrap();
    assert_eq!(hives.len(), 24);
    assert!(hives.iter().all(|h| h.name != "saiku"));
}

#[test]
fn an_owner_description_in_the_registry_is_shown_on_one_line() {
    // hivecommons/hive#24809 adds `description` to each registry entry.
    let mut registry = registry();
    entry_mut(&mut registry, "projectbluefin/common")["description"] =
        Value::String("  The next generation\nLinux workstation  ".into());
    let hives = parse_registry(&registry).unwrap();
    let bluefin = hives.iter().find(|h| h.name == "bluefin").unwrap();
    assert_eq!(bluefin.description.as_deref(), Some("The next generation Linux workstation"));
}

#[test]
fn entries_without_an_https_address_are_skipped() {
    let mut registry = registry();
    entry_mut(&mut registry, "spiculedata/saiku")["dashboardUrl"] = Value::String("http://saiku.example".into());
    entry_mut(&mut registry, "rothgar/awesome-tuis")
        .as_object_mut()
        .unwrap()
        .remove("dashboardUrl");
    let hives = parse_registry(&registry).unwrap();
    assert_eq!(hives.len(), 23);
}

#[test]
fn the_registry_and_the_older_hive_list_are_told_apart_by_endpoint() {
    // An /api/hives answer has no dashboardUrl, so read as a registry it
    // lists nothing; read as what it is, it lists its hives.
    let older = serde_json::json!({"hives": [
        {"id": "r1", "project_name": "Forager", "org": "hivecommons", "hub_url": "https://forager.example"}
    ]});
    assert!(parse_registry(&older).unwrap().is_empty());
    assert_eq!(parse_hub_listing(&older).unwrap()[0].name, "forager");
    assert!(parse_registry(&serde_json::json!({})).is_err());
}

#[test]
fn descriptions_are_one_line_of_plain_text() {
    assert_eq!(one_line("a\tb\r\nc").as_deref(), Some("a b c"));
    assert_eq!(one_line(" \n "), None);
    let long = one_line(&"word ".repeat(100)).unwrap();
    assert!(long.chars().count() <= 200);
    assert!(long.ends_with("..."));
}
