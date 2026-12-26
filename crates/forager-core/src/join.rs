//! Choosing and joining a hive, the hive's model rules, and consent.
//!
//! Joining goes through hivectl, so the hives a contributor has joined are
//! hivectl's profiles: Forager never keeps its own list. A hive joined here
//! shows in `hivectl hives list`, and one added or removed there shows here
//! the next time Forager reads the list.
//!
//! No task may be taken for a hive until the contributor has confirmed
//! [`CONSENT_STATEMENT`] for that hive and AI tool, and the tool, model and
//! effort they chose meet the hive's rules.

use crate::hive::address::HiveAddress;
use crate::hive::{http, Admission, Hive, HiveError, HiveListing, JoinedHive};
use crate::settings::Settings;
use crate::state::HiveRef;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// The AI tool Forager lends when the contributor has chosen none: Claude
/// Code, by the name hivectl has for it.
pub const DEFAULT_TOOL: &str = "claude";

/// Google's Antigravity CLI, by the name hivectl has for it.
pub const AGY_TOOL: &str = "agy";

/// The AI tools Forager can lend, by the names hivectl has for them.
pub const TOOLS: [&str; 2] = [DEFAULT_TOOL, AGY_TOOL];

/// The Claude models Forager offers, newest first: Claude Code takes each of
/// these names as it is. This is the only list; a hive is asked which of them
/// it accepts ([`offered_models`]). A model that is not here can be typed.
pub const CLAUDE_MODELS: [&str; 6] = [
    "claude-opus-5-6",
    "claude-sonnet-5-6",
    "claude-fable-5-2",
    "claude-haiku-5-5",
    "claude-opus-5-5",
    "claude-sonnet-5-5",
];

/// The models Forager offers for agy. An agy model's name ends in the effort
/// it runs at. A model that is not here can be typed.
pub const AGY_MODELS: [&str; 8] = [
    "gemini-helium-high",
    "gemini-helium-medium",
    "gemini-4-neon-high",
    "gemini-4-neon-medium",
    "gemini-4-hydrogen-high",
    "claude-opus-5-5-high",
    "claude-opus-5-5-medium",
    "claude-sonnet-5-5-high",
];

/// The models Forager offers for `tool`.
pub fn models_for(tool: &str) -> &'static [&'static str] {
    if tool == AGY_TOOL {
        &AGY_MODELS
    } else {
        &CLAUDE_MODELS
    }
}

/// The statement a contributor confirms, by an explicit action, before the
/// first task for a hive runs. Each paragraph is one point of the spec's
/// "Consent before work starts" requirement.
pub const CONSENT_STATEMENT: [&str; 4] = [
    "An AI agent will run commands on this computer, inside a container that Forager starts for each task. It can read and change only what is in that container.",
    "It opens public pull requests and writes public comments on GitHub under your GitHub name. Anyone can see them, and they stay after you stop.",
    "Your GitHub and AI tool sign-ins stay on this computer. Forager and hivectl pass them to the task's container and never send them to the hive.",
    "You can stop at any time: Pause holds the current task, \"No new tasks\" finishes it and takes nothing more, and Quit lets you finish it or hand it back now.",
];

/// The confirmation the contributor gives, worded as the action they take.
pub const CONSENT_CONFIRMATION: &str =
    "I understand, and I agree to let an AI agent work for this hive on this computer.";

/// Reasoning-effort levels, lowest first.
pub const EFFORT_LEVELS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

/// Position of an effort level in [`EFFORT_LEVELS`], ignoring case.
pub fn effort_rank(effort: &str) -> Option<usize> {
    EFFORT_LEVELS
        .iter()
        .position(|level| level.eq_ignore_ascii_case(effort.trim()))
}

/// The effort an agy model runs at, which is the end of its name: "high" for
/// "gemini-helium-high". `None` when the name does not say it, and for every
/// other tool. The window has the same rule (`effortInName` in
/// `ui/ai-tool.ts`).
pub fn effort_in_name(tool: &str, model: &str) -> Option<&'static str> {
    let ends = |level: &&str| model.strip_suffix(level).is_some_and(|start| start.ends_with('-'));
    EFFORT_LEVELS.into_iter().find(|level| tool == AGY_TOOL && ends(level))
}

/// The tool, model and effort a contributor chose to lend.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ModelChoice {
    pub tool: String,
    pub model: String,
    pub effort: String,
}

/// A hive's rules set against the contributor's choice.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RulesCheck {
    /// Whether this choice may be started for the hive.
    pub can_start: bool,
    /// Why it cannot, in words for the contributor. `None` when it can.
    pub why: Option<String>,
    /// The model names or patterns the hive reports. Empty when it gives no list.
    pub accepted_models: Vec<String>,
    pub accepted_models_are_patterns: bool,
    /// The lowest effort the hive reports, if it gives one.
    pub min_effort: Option<String>,
    /// The hive has no model list in force. Known only from a check made
    /// with no model; `false` for every other check.
    pub any_model: bool,
}

/// Why nothing can start while no model is chosen. The window says the same
/// before any check (`startBlockedReason` in `ui/hive-choice.ts`).
const NO_MODEL_YET: &str = "Choose a model and effort to check them against the hive's rules.";

/// Set a hive's answer for `choice` against the choice itself.
///
/// The hive's answer is authoritative when it refuses. When it accepts,
/// Forager still refuses a model outside the accepted list or an effort
/// below the minimum it reports, so a hive whose check answers loosely
/// cannot start a setup its own rules would refuse.
pub fn check_rules(choice: &ModelChoice, admission: &Admission) -> RulesCheck {
    let refuse = |why: String| RulesCheck {
        can_start: false,
        why: Some(why),
        accepted_models: admission.accepted_models.clone(),
        accepted_models_are_patterns: admission.accepted_models_are_patterns,
        min_effort: admission.min_effort.clone(),
        any_model: false,
    };

    if !admission.allowed {
        let why = admission
            .reason
            .clone()
            .filter(|r| !r.trim().is_empty())
            .unwrap_or_else(|| "This hive does not accept this setup.".to_string());
        return refuse(why);
    }

    // No model chosen yet: nothing can start, and the answer says what the
    // hive accepts. A hive with a model list in force sends a note with it.
    if choice.model.trim().is_empty() {
        return RulesCheck {
            any_model: admission.note.is_none() && admission.accepted_models.is_empty(),
            ..refuse(NO_MODEL_YET.to_string())
        };
    }

    // Patterns are the hive's to match; its answer already applied them.
    if !admission.accepted_models.is_empty()
        && !admission.accepted_models_are_patterns
        && !admission.accepted_models.iter().any(|m| m == &choice.model)
    {
        return refuse(format!(
            "This hive does not accept the model {}. It accepts: {}.",
            choice.model,
            admission.accepted_models.join(", ")
        ));
    }

    if let Some(min) = &admission.min_effort {
        match (effort_rank(&choice.effort), effort_rank(min)) {
            (Some(chosen), Some(minimum)) if chosen < minimum => {
                return refuse(format!(
                    "This hive needs effort {} or higher; {} is lower.",
                    min, choice.effort
                ));
            }
            (None, _) => {
                return refuse(format!(
                    "Effort {} is not one Forager knows ({}).",
                    choice.effort,
                    EFFORT_LEVELS.join(", ")
                ));
            }
            _ => {}
        }
    }

    RulesCheck {
        can_start: true,
        why: None,
        accepted_models: admission.accepted_models.clone(),
        accepted_models_are_patterns: admission.accepted_models_are_patterns,
        min_effort: admission.min_effort.clone(),
        any_model: false,
    }
}

/// Ask the hive about `choice` and set its answer against it.
pub fn check_hive_rules(
    client: &dyn Hive,
    hive: &str,
    choice: &ModelChoice,
) -> Result<RulesCheck, HiveError> {
    let admission = client.check_model(hive, &choice.tool, &choice.model, &choice.effort)?;
    Ok(check_rules(choice, &admission))
}

/// Which of the models Forager offers for one AI tool a hive accepts.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ModelOffer {
    /// The models the hive accepts, in the order of [`models_for`].
    pub models: Vec<String>,
    /// Whether the hive answered for every one of them.
    pub all_answered: bool,
}

/// Ask the hive which of [`CLAUDE_MODELS`] it accepts.
pub fn offered_models(client: &dyn Hive, hive: &str) -> Result<ModelOffer, HiveError> {
    offered_models_for(client, hive, DEFAULT_TOOL)
}

/// Ask the hive which of the models Forager offers for `tool` it accepts.
/// They are asked for at the highest effort, which meets every minimum, so the
/// answer is about the model alone and holds whatever effort is chosen.
pub fn offered_models_for(
    client: &dyn Hive,
    hive: &str,
    tool: &str,
) -> Result<ModelOffer, HiveError> {
    let highest = EFFORT_LEVELS[EFFORT_LEVELS.len() - 1];
    let offered = models_for(tool);
    let accepted = client.check_models(hive, tool, offered, highest)?;
    Ok(ModelOffer {
        models: offered
            .iter()
            .zip(&accepted)
            .filter(|(_, accepted)| **accepted == Some(true))
            .map(|(model, _)| model.to_string())
            .collect(),
        all_answered: accepted.iter().all(Option::is_some),
    })
}

/// Fails with [`HiveError::ConsentRequired`] until the contributor has
/// confirmed the consent statement for this hive and tool.
pub fn require_consent(settings: &Settings, hive: &str, tool: &str) -> Result<(), HiveError> {
    if settings.has_consent(hive, tool) {
        Ok(())
    } else {
        Err(HiveError::ConsentRequired {
            hive: hive.to_string(),
            tool: tool.to_string(),
        })
    }
}

/// Whether a task may be taken for `hive` with `choice`: consent confirmed
/// and the hive's rules met. Consent is checked first, so a contributor who
/// has not agreed is never sent to the hive's check at all.
pub fn may_take_task(
    settings: &Settings,
    client: &dyn Hive,
    hive: &str,
    choice: &ModelChoice,
) -> Result<(), HiveError> {
    require_consent(settings, hive, &choice.tool)?;
    let check = check_hive_rules(client, hive, choice)?;
    if check.can_start {
        Ok(())
    } else {
        Err(HiveError::ModelNotAccepted {
            model: check.why.unwrap_or_else(|| choice.model.clone()),
        })
    }
}

/// A hive on a hub, with whether hivectl already has it as a profile.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HubHive {
    #[serde(flatten)]
    pub listing: HiveListing,
    pub joined: bool,
}

/// The hub's hives, each marked joined when hivectl has a profile for it on
/// the same hive address, whatever the profile is named. Where several
/// listings share one address, the name decides between them.
pub fn hub_hives(client: &dyn Hive, hub: &str) -> Result<Vec<HubHive>, HiveError> {
    let listings = client.hubs_hives(hub)?;
    let joined = client.joined_hives()?;
    let addresses: Vec<String> = listings
        .iter()
        .map(|l| l.hub_url.clone().unwrap_or_else(|| hub.to_string()))
        .collect();
    Ok(listings
        .into_iter()
        .enumerate()
        .map(|(i, listing)| {
            let shared = addresses.iter().filter(|a| same_hub(a, &addresses[i])).count() > 1;
            let is_joined = matching_profile(&joined, &listing.name, &addresses[i], shared).is_some();
            HubHive {
                listing,
                joined: is_joined,
            }
        })
        .collect())
}

/// The hive that answers at an address the contributor typed.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FoundHive {
    /// The name hivectl has for the hive, or the one it will get.
    pub name: String,
    /// The address to show, and the one to join it at.
    pub shown: String,
    pub address: String,
    /// The address is without encryption.
    pub http: bool,
    /// The contributor has accepted that for this hive.
    pub accepted: bool,
    /// hivectl has a profile for the hive.
    pub joined: bool,
    /// The name another of the contributor's hives already has, when this one
    /// gets another name for that reason.
    pub name_taken: Option<String>,
    pub open_work: Option<u32>,
    pub description: Option<String>,
}

/// Ask what answers at `typed`, without a login and without registering.
/// `accepted` has the hives whose unencrypted address was accepted, as
/// [`crate::settings::Settings::http_accepted`].
pub fn find_hive(
    client: &dyn Hive,
    typed: &str,
    accepted: &HashMap<String, String>,
) -> Result<FoundHive, HiveError> {
    let address = HiveAddress::parse(typed)?;
    address.refuse_this_computer()?;
    let status = http::block_on_hive(typed, |client| async move { client.hive_status().await })?;
    Ok(found_hive(&address, status, &client.joined_hives()?, accepted))
}

/// [`find_hive`] once the hive has answered.
pub fn found_hive(
    address: &HiveAddress,
    status: http::HiveStatus,
    profiles: &[JoinedHive],
    accepted: &HashMap<String, String>,
) -> FoundHive {
    let base = address.base();
    let joined = profiles.iter().find(|p| same_hub(&p.hub, &base));
    let wanted = address.suggested_name();
    let name = match joined {
        Some(profile) => profile.name.clone(),
        None => {
            // hivectl looks a name up among the hives and their relays.
            let taken = |name: &str| {
                let mut names = profiles.iter().flat_map(|p| p.relays.iter().chain([&p.name]));
                names.any(|taken| taken.eq_ignore_ascii_case(name))
            };
            // Bounded, so that a search that never succeeds cannot run for
            // ever: no contributor has a thousand relays called home-2,
            // home-3, ...
            let numbered = (2..1000).map(|n| format!("{wanted}-{n}"));
            let mut names = std::iter::once(wanted.clone()).chain(numbered);
            names.find(|name| !taken(name)).unwrap_or_else(|| wanted.clone())
        }
    };
    FoundHive {
        http: address.is_http(),
        accepted: accepted.get(&name) == Some(&base),
        joined: joined.is_some(),
        name_taken: (joined.is_none() && name != wanted).then_some(wanted),
        address: joined.map_or_else(|| address.contribute(), |profile| profile.hub.clone()),
        shown: base,
        open_work: status.open_work,
        description: status.description,
        name,
    }
}

/// Refuse a hive name hivectl would not take as a profile name, or would
/// read as an option.
pub fn validate_hive_name(hive: &str) -> Result<(), HiveError> {
    let ok = !hive.is_empty()
        && hive.len() <= 64
        && !hive.starts_with('-')
        && hive.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if ok {
        Ok(())
    } else {
        Err(HiveError::Other(format!(
            "{hive:?} cannot be a hive name: use letters, digits, '-', '_' and '.', not starting with '-'"
        )))
    }
}

/// Whether two hub addresses name the same hive (`wss://x/contribute` and
/// `https://x` do).
pub fn same_hub(a: &str, b: &str) -> bool {
    match (HiveAddress::parse(a), HiveAddress::parse(b)) {
        (Ok(a), Ok(b)) => a.base().eq_ignore_ascii_case(&b.base()),
        _ => a.trim_end_matches('/').eq_ignore_ascii_case(b.trim_end_matches('/')),
    }
}

/// The profile hivectl keeps for a hive at `address`. The address decides;
/// the name only picks between profiles on the same address, and is required
/// when `shared` says other hives live at that address too. A profile with
/// no recorded address can only be matched by name.
fn matching_profile<'a>(
    profiles: &'a [JoinedHive],
    name: &str,
    address: &str,
    shared: bool,
) -> Option<&'a JoinedHive> {
    let same: Vec<&JoinedHive> = profiles
        .iter()
        .filter(|p| !p.hub.is_empty() && same_hub(&p.hub, address))
        .collect();
    if let Some(p) = same.iter().find(|p| p.name.eq_ignore_ascii_case(name)) {
        return Some(p);
    }
    if !shared {
        if let Some(p) = same.first() {
            return Some(p);
        }
    }
    profiles
        .iter()
        .find(|p| p.hub.is_empty() && p.name.eq_ignore_ascii_case(name))
}

/// Join `hive` on `hub` through hivectl, then read hivectl's list back to
/// confirm the profile is there. Joining a hive hivectl already has is not
/// an error: the existing profile is used, unchanged. A profile of the same
/// name on a different hub is refused rather than used in its place.
pub fn join_hive(client: &dyn Hive, hub: &str, hive: &str) -> Result<HiveRef, HiveError> {
    join_hive_at(client, hub, None, hive)
}

/// [`join_hive`] for a hive picked from a hub's list: `hub` is the hub the
/// list came from and `address` is the hive's own address. The hub's list is
/// read from `hub`, because a hive does not answer for it; hivectl's
/// profiles are matched against `address`, and a new join registers there.
/// With no `address`, `hub` is used for both, as [`join_hive`] does.
pub fn join_hive_at(
    client: &dyn Hive,
    hub: &str,
    address: Option<&str>,
    hive: &str,
) -> Result<HiveRef, HiveError> {
    validate_hive_name(hive)?;
    if let Some(existing) = find_joined(client, hub, address, hive)? {
        return Ok(hive_ref(hub, address.unwrap_or(hub), hive, &existing, client));
    }

    let joined = client.join(address.unwrap_or(hub), hive)?;

    match find_joined(client, hub, address, hive)? {
        Some(existing) => Ok(HiveRef {
            hub_url: if existing.hub.is_empty() { joined.hub_url } else { existing.hub },
            ..joined
        }),
        None => Err(HiveError::Other(format!(
            "hivectl reported joining {hive}, but its hive list does not show it"
        ))),
    }
}

fn find_joined(
    client: &dyn Hive,
    hub: &str,
    address: Option<&str>,
    hive: &str,
) -> Result<Option<JoinedHive>, HiveError> {
    let profiles = client.joined_hives()?;
    let listings = client.hubs_hives(hub).unwrap_or_default();
    let address = address.map(str::to_string).unwrap_or_else(|| {
        listings
            .iter()
            .find(|l| l.name.eq_ignore_ascii_case(hive))
            .and_then(|l| l.hub_url.clone())
            .unwrap_or_else(|| hub.to_string())
    });
    // Without a listing for this hive, other hives may share the address.
    let shared = listings.iter().filter(|l| l.name.eq_ignore_ascii_case(hive)).count() != 1
        || listings
            .iter()
            .filter(|l| same_hub(l.hub_url.as_deref().unwrap_or(hub), &address))
            .count()
            > 1;
    if let Some(profile) = matching_profile(&profiles, hive, &address, shared) {
        return Ok(Some(profile.clone()));
    }
    if let Some(profile) = profiles.iter().find(|j| j.name.eq_ignore_ascii_case(hive)) {
        return Err(HiveError::Other(format!(
            "You already have a hive named {} in hivectl, on {}, not {address}. Remove or rename it with hivectl first.",
            profile.name, profile.hub
        )));
    }
    Ok(None)
}

fn hive_ref(
    hub: &str,
    address: &str,
    hive: &str,
    existing: &JoinedHive,
    client: &dyn Hive,
) -> HiveRef {
    let listing = client
        .hubs_hives(hub)
        .ok()
        .and_then(|hives| hives.into_iter().find(|h| h.name.eq_ignore_ascii_case(hive)));
    HiveRef {
        hub_url: if existing.hub.is_empty() { address.to_string() } else { existing.hub.clone() },
        hive_name: existing.name.clone(),
        description: listing.as_ref().and_then(|l| l.description.clone()),
        open_work_count: listing.and_then(|l| l.open_work).unwrap_or(0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choice(model: &str, effort: &str) -> ModelChoice {
        ModelChoice {
            tool: DEFAULT_TOOL.into(),
            model: model.into(),
            effort: effort.into(),
        }
    }

    fn accepting(models: &[&str], min_effort: Option<&str>) -> Admission {
        Admission {
            allowed: true,
            accepted_models: models.iter().map(|m| m.to_string()).collect(),
            min_effort: min_effort.map(str::to_string),
            ..Admission::default()
        }
    }

    #[test]
    fn a_found_hive_keeps_its_profile_and_never_takes_another_ones_name() {
        let status = || http::HiveStatus { open_work: Some(5), description: None };
        let profile = |name: &str, hub: &str| JoinedHive {
            name: name.into(),
            hub: hub.into(),
            active: false,
            disabled: false,
            relays: vec!["home-2".into()],
        };
        let address = HiveAddress::parse("http://home.example:3001").unwrap();
        let none = HashMap::new();

        let new = found_hive(&address, status(), &[], &none);
        assert_eq!((new.name.as_str(), new.joined, new.name_taken), ("home", false, None));
        assert_eq!((new.shown.as_str(), new.http, new.accepted), ("http://home.example:3001", true, false));
        assert_eq!(new.address, "ws://home.example:3001/contribute");

        // The encrypted address is another hive's, and a relay has "home-2".
        let other = [profile("Home", "wss://home.example:3001/contribute")];
        let beside = found_hive(&address, status(), &other, &none);
        assert_eq!((beside.name.as_str(), beside.joined), ("home-3", false));
        assert_eq!(beside.name_taken.as_deref(), Some("home"));

        let known = [profile("bees", "http://home.example:3001/contribute")];
        let accepted = HashMap::from([("bees".to_string(), address.base())]);
        let found = found_hive(&address, status(), &known, &accepted);
        assert_eq!((found.name.as_str(), found.joined, found.accepted), ("bees", true, true));
        assert_eq!((found.address, found.name_taken), (known[0].hub.clone(), None));
    }

    #[test]
    fn effort_levels_are_ordered() {
        assert!(effort_rank("low") < effort_rank("medium"));
        assert!(effort_rank("high") < effort_rank("max"));
        assert_eq!(effort_rank("HIGH"), effort_rank("high"));
        assert_eq!(effort_rank("extreme"), None);
    }

    #[test]
    fn accepted_choice_can_start() {
        let check = check_rules(&choice("opus", "high"), &accepting(&["opus"], Some("medium")));
        assert!(check.can_start);
        assert_eq!(check.why, None);
    }

    #[test]
    fn hive_refusal_shows_its_reason() {
        let admission = Admission {
            allowed: false,
            reason: Some("Haiku is not accepted here".into()),
            accepted_models: vec!["opus".into()],
            ..Admission::default()
        };
        let check = check_rules(&choice("haiku", "high"), &admission);
        assert!(!check.can_start);
        assert_eq!(check.why.as_deref(), Some("Haiku is not accepted here"));
    }

    #[test]
    fn refusal_without_reason_still_says_why() {
        let admission = Admission::default();
        let check = check_rules(&choice("opus", "high"), &admission);
        assert!(!check.can_start);
        assert!(check.why.is_some());
    }

    #[test]
    fn model_outside_the_list_is_refused_even_if_allowed() {
        let check = check_rules(&choice("haiku", "high"), &accepting(&["opus", "sonnet"], None));
        assert!(!check.can_start);
        assert!(check.why.unwrap().contains("opus, sonnet"));
    }

    #[test]
    fn model_patterns_are_left_to_the_hive_and_sent_to_the_window() {
        for allowed in [true, false] {
            let admission = Admission {
                allowed,
                accepted_models: vec!["claude-opus-*".into()],
                accepted_models_are_patterns: true,
                ..Admission::default()
            };
            let check = check_rules(&choice("claude-opus-5-5", "high"), &admission);
            assert_eq!(check.can_start, allowed);
            let payload = serde_json::to_value(check).unwrap();
            assert_eq!(payload["accepted_models_are_patterns"], true);
        }
    }

    #[test]
    fn hive_names_that_hivectl_would_misread_are_refused() {
        assert!(validate_hive_name("bees").is_ok());
        assert!(validate_hive_name("my.hive_2").is_ok());
        assert!(validate_hive_name("--hub").is_err());
        assert!(validate_hive_name("-x").is_err());
        assert!(validate_hive_name("two words").is_err());
        assert!(validate_hive_name("").is_err());
    }

    #[test]
    fn hub_addresses_compare_by_origin() {
        assert!(same_hub("wss://bees.example/contribute", "https://bees.example"));
        assert!(same_hub("https://bees.example/", "https://BEES.example"));
        assert!(!same_hub("wss://bees.example/contribute", "https://wasps.example"));
    }

    #[test]
    fn effort_below_minimum_is_refused() {
        let check = check_rules(&choice("opus", "low"), &accepting(&["opus"], Some("medium")));
        assert!(!check.can_start);
        assert!(check.why.unwrap().contains("medium"));
    }

    #[test]
    fn unknown_effort_is_refused_when_the_hive_sets_a_minimum() {
        let check = check_rules(&choice("opus", "turbo"), &accepting(&["opus"], Some("medium")));
        assert!(!check.can_start);
    }

    #[test]
    fn consent_is_required_per_hive_and_tool() {
        let mut settings = Settings::new();
        assert!(matches!(
            require_consent(&settings, "bees", DEFAULT_TOOL),
            Err(HiveError::ConsentRequired { .. })
        ));
        settings.set_consent("bees", DEFAULT_TOOL, true);
        assert!(require_consent(&settings, "bees", DEFAULT_TOOL).is_ok());
        assert!(require_consent(&settings, "wasps", DEFAULT_TOOL).is_err());
        assert!(require_consent(&settings, "bees", "other-tool").is_err());
    }

    #[test]
    fn consent_statement_covers_every_point() {
        let text = CONSENT_STATEMENT.join(" ").to_lowercase();
        for needle in ["container", "public pull requests", "github name", "stay on this computer", "stop"] {
            assert!(text.contains(needle), "consent statement does not mention {needle:?}");
        }
    }

    #[test]
    fn getting_started_doc_quotes_the_consent_statement() {
        let doc = include_str!("../../../docs/getting-started.md");
        for point in CONSENT_STATEMENT {
            assert!(doc.contains(point), "docs/getting-started.md does not quote {point:?}");
        }
        assert!(doc.contains(CONSENT_CONFIRMATION), "docs/getting-started.md does not quote the confirmation");
    }

    #[test]
    fn a_check_with_no_model_says_what_the_hive_accepts_and_cannot_start() {
        use serde_json::json;

        const CHOOSE: &str = "Choose a model and effort to check them against the hive's rules.";
        const NOTE: &str = "No model reported: this hive accepts only listed models.";
        // What the window receives for the hive's answer to a check with this model.
        let window = |model: &str, answer: &serde_json::Value| {
            let check = check_rules(&choice(model, "high"), &http::parse_admission(answer));
            serde_json::to_value(check).unwrap()
        };

        // The model list is in force and the hive lists patterns.
        let answer = json!({
            "allowed": true,
            "note": NOTE,
            "accepted_models": ["claude-opus-5", "claude-sonnet-5", "claude-fable-5", "gpt-6-sol"],
            "accepted_models_are_patterns": true,
            "model_guidance": "This hive accepts only certain models. Ask a maintainer if yours is not listed."
        });
        let patterns = window("", &answer);
        assert_eq!(patterns["can_start"], false, "no model, on a hive that lists patterns");
        assert_eq!(patterns["why"], CHOOSE);
        assert_eq!(patterns["accepted_models"], answer["accepted_models"]);
        assert_eq!(patterns["accepted_models_are_patterns"], true);
        assert_eq!(patterns["any_model"], false);

        // The model list is in force and the hive lists names.
        let answer = json!({
            "allowed": true,
            "note": NOTE,
            "accepted_models": ["Opus 5", "Sonnet 5"],
            "min_reasoning_effort": "high"
        });
        let names = window("", &answer);
        assert_eq!(names["can_start"], false, "no model, on a hive that lists names");
        assert_eq!(names["why"], CHOOSE);
        assert_eq!(names["accepted_models"], answer["accepted_models"]);
        assert_eq!(names["min_effort"], "high");
        assert_eq!(names["any_model"], false);

        // The model list is in force and the hive cannot list it.
        let answer = json!({
            "allowed": true,
            "note": NOTE,
            "model_guidance": "This hive accepts only certain models. Ask a maintainer which ones."
        });
        let hidden = window("", &answer);
        assert_eq!(hidden["can_start"], false, "no model, on a hive that cannot list its models");
        assert_eq!(hidden["any_model"], false, "a hive that sends a note limits its models");

        // No model list is in force: the hive allows, and sends no note.
        let answer = json!({ "allowed": true });
        let open = window("", &answer);
        assert_eq!(open["can_start"], false, "no model, on a hive that takes any model");
        assert_eq!(open["why"], CHOOSE);
        assert_eq!(open["any_model"], true);

        // The same answer for a model that was typed says nothing about other models.
        let typed = window("claude-opus-5-5", &answer);
        assert_eq!(typed["can_start"], true);
        assert_eq!(typed["any_model"], false);
    }
}
