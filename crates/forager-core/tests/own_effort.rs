//! AI tools that no effort chosen in Forager reaches. One saved for such a tool
//! must not decide whether a hive takes it.

use forager_core::hive::fake::FakeHiveClient;
use forager_core::hive::Admission;
use forager_core::join::{check_hive_rules, ModelChoice};
use forager_core::settings::{SavedModel, Settings};
use forager_core::tools::effort_for;

const OWN: [&str; 8] =
    ["goose", "litellm", "llm-d", "omp", "openhands", "openrouter", "pi", "vllm"];

/// An effort that was saved while Forager still offered one is not used.
#[test]
fn a_saved_effort_is_not_used_for_a_tool_it_does_not_reach() {
    for tool in OWN.into_iter().chain(["claude"]) {
        let mut settings = Settings::default();
        let saved = SavedModel { model: "some-model".into(), effort: "low".into() };
        settings.default_models.insert(tool.into(), saved);
        let start = settings.model_for_tool("bees", tool).unwrap();
        let expected = if tool == "claude" { "low" } else { "high" };
        assert_eq!((start.model.as_str(), start.effort.as_str()), ("some-model", expected), "{tool}");
        assert_eq!(effort_for(tool, "low"), expected, "{tool}");
    }
}

/// The hive is asked at `high`, and its minimum is held against that.
#[test]
fn a_hive_with_a_minimum_is_asked_at_high() {
    for (minimum, accepted) in [("high", true), ("max", false)] {
        for tool in OWN {
            let hive = FakeHiveClient::default();
            for effort in ["low", "high"] {
                let allowed = effort == "high" && accepted;
                let reason = (!allowed).then(|| "The effort is too low".to_string());
                let min_effort = Some(minimum.to_string());
                let admission = Admission { allowed, reason, min_effort, ..Admission::default() };
                hive.set_admission("bees", tool, "some-model", effort, admission);
            }
            let choice =
                ModelChoice { tool: tool.into(), model: "some-model".into(), effort: "low".into() };
            let check = check_hive_rules(&hive, "bees", &choice).unwrap();
            assert_eq!(check.can_start, accepted, "{tool}, minimum {minimum}: {:?}", check.why);
        }
    }
}
