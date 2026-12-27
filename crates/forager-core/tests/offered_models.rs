//! Which models Forager offers on a hive with a minimum effort.

use forager_core::hive::fake::FakeHiveClient;
use forager_core::hive::Admission;
use forager_core::join::offered_models_for;
use forager_core::tools::models_for;

/// A hive with the minimum effort `minimum` that also refuses an effort it does
/// not know ("Reject Unknown Effort"). `known` is hive's list of efforts for
/// `tool`, lowest first. A minimum above the last of them counts as the last,
/// as in hive's `ReasoningEffortMeetsFloor`.
fn hive(tool: &str, known: &[&str], minimum: &str) -> FakeHiveClient {
    let hive = FakeHiveClient::default();
    let lowest = known.iter().position(|effort| *effort == minimum).unwrap_or(known.len() - 1);
    for model in models_for(tool) {
        for effort in ["low", "medium", "high", "xhigh", "max"] {
            let rank = known.iter().position(|known| *known == effort);
            let reason = match rank {
                None => Some(format!("Reasoning effort {effort:?} is not recognised for backend {tool:?}")),
                Some(rank) if rank < lowest => Some(format!("Reasoning effort {effort:?} is below this hive's floor")),
                Some(_) => None,
            };
            let admission = Admission { allowed: reason.is_none(), reason, ..Admission::default() };
            hive.set_admission("bees", tool, model, effort, admission);
        }
    }
    hive
}

/// The models offered for `tool`, once for each minimum effort in `minimums`.
fn all_are_offered(tool: &str, known: &[&str], minimums: &[&str]) {
    for minimum in minimums {
        let offer = offered_models_for(&hive(tool, known, minimum), "bees", tool).unwrap();
        assert!(offer.all_answered);
        assert_eq!(offer.models, models_for(tool), "{tool} with the minimum effort {minimum}");
    }
}

/// hive has no effort `max` for Codex.
#[test]
fn a_hive_that_refuses_unknown_efforts_still_offers_codex_models() {
    all_are_offered("codex", &["minimal", "low", "medium", "high", "xhigh"], &["high", "xhigh", "max"]);
}

/// Nor for Cline.
#[test]
fn a_hive_that_refuses_unknown_efforts_still_offers_cline_models() {
    assert!(!models_for("cline").is_empty());
    all_are_offered("cline", &["none", "low", "medium", "high", "xhigh"], &["high", "xhigh", "max"]);
}

/// A hive can ask for `max`, so Claude Code's models are asked for at `max`.
#[test]
fn claude_code_models_are_offered_where_the_minimum_is_max() {
    all_are_offered("claude", &["low", "medium", "high", "xhigh", "max"], &["high", "max"]);
}
