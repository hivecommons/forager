//! The names a relay can be given, and why one is refused.

use crate::hive::{Hive, HiveError};

/// Why `name` is not a relay name, in words about the name.
pub(super) fn refused_relay_name(name: &str) -> String {
    let mut odd: Vec<char> = Vec::new();
    for c in name.trim().chars() {
        let fine = c.is_ascii_alphanumeric() || c == '-' || c == '_';
        if !fine && !odd.contains(&c) {
            odd.push(c);
        }
    }
    if odd.is_empty() {
        return format!(
            "A relay name is at most {} characters",
            crate::settings::MAX_ROLE_LENGTH
        );
    }
    let shown = odd.iter().map(|c| format!("\"{c}\"")).collect::<Vec<_>>().join(" ");
    format!(
        "A relay name can have only letters, digits, \"-\" and \"_\". It cannot have {shown}"
    )
}

/// Why starting the relay `name` for `hive` must be refused, if it must:
/// hivectl resolves a relay name across every hive's profiles, so a name
/// that is not a relay saved for `hive` could start another hive's relay
/// (or that hive's own), which the contributor has not agreed to lend
/// compute to through this hive. A name that is a joined hive's profile
/// is refused for the same reason: hivectl resolves the profiles first,
/// so it would command that hive, not the relay saved under the name —
/// even when the joined hive has a relay saved under it.
pub fn named_start_refusal(client: &dyn Hive, hive: &str, name: &str) -> Option<String> {
    let hives = match client.joined_hives() {
        Ok(hives) => hives,
        Err(e) => return Some(e.to_string()),
    };
    if let Some(profile) = hives
        .iter()
        .find(|h| h.name.eq_ignore_ascii_case(name))
        .map(|h| h.name.as_str())
    {
        return Some(format!(
            "{name} is the profile of the joined hive {profile}, which hivectl commands instead of a relay"
        ));
    }
    // A copy is the hive's own when its relay is, or when it is one of the
    // hive's own relay.
    let relay = match crate::settings::copy_of(name) {
        Some((relay, _)) if relay.eq_ignore_ascii_case(hive) => return None,
        Some((relay, _)) => relay,
        None => name,
    };
    match hives
        .into_iter()
        .filter(|h| h.name.eq_ignore_ascii_case(hive))
        .flat_map(|h| h.relays)
        .find(|r| r.eq_ignore_ascii_case(relay))
    {
        Some(_) => None,
        None => Some(format!("{} is not one of {hive}'s saved relays", crate::settings::shown_name(name))),
    }
}

/// The spelling hivectl lists for the relay `name` saved for `hive`, or
/// `None` when it lists none.
pub(super) fn saved_relay_name(client: &dyn Hive, hive: &str, name: &str) -> Result<Option<String>, HiveError> {
    Ok(client
        .joined_hives()?
        .into_iter()
        .filter(|h| h.name.eq_ignore_ascii_case(hive))
        .flat_map(|h| h.relays)
        .find(|r| r.eq_ignore_ascii_case(name)))
}

/// The joined hive whose profile is named `name`, if one is. hivectl
/// resolves a relay name against the hive profiles first, so a relay
/// named like a profile is commanded as that hive: `relay start` runs its
/// own relay under the joined hive's consent, and `hives remove` deletes
/// the profile with its registration token. A name that collides is
/// refused where a relay is saved, changed, started or removed — including
/// a relay saved with hivectl in a shell, which the guards on changing,
/// starting and removing still see.
pub(super) fn colliding_profile(client: &dyn Hive, name: &str) -> Result<Option<String>, HiveError> {
    Ok(client
        .joined_hives()?
        .into_iter()
        .find(|hive| hive.name.eq_ignore_ascii_case(name))
        .map(|hive| hive.name))
}
