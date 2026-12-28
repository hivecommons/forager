//! AI tools that no effort chosen in Forager reaches. One saved for such a tool
//! must not decide whether a hive takes it, and nobody is told that it runs at
//! one: its relay tells the hive that the effort is not known.

use forager_core::hive::Admission;
use forager_core::hive::fake::FakeHiveClient;
use forager_core::join::{ModelChoice, RulesCheck, check_hive_rules};
use forager_core::settings::{SavedModel, Settings};
use forager_core::tools::effort_for;

const OWN: [&str; 7] = ["goose", "litellm", "llm-d", "openhands", "openrouter", "pi", "vllm"];

/// An effort that was saved while Forager still offered one is not used, and
/// none is sent in its place.
#[test]
fn no_effort_is_sent_for_a_tool_it_does_not_reach() {
    for tool in OWN {
        let mut settings = Settings::default();
        let saved = SavedModel { model: "some-model".into(), effort: "low".into() };
        settings.default_models.insert(tool.into(), saved);
        let start = settings.model_for_tool("bees", tool).unwrap();
        assert_eq!(start.model, "some-model", "{tool}");
        assert_eq!(effort_for(tool, &start.effort), "", "{tool}");
    }
}

/// hive's relay gives Oh My Pi the effort since v6.442.23 (`omp --thinking`).
#[test]
fn the_effort_chosen_for_oh_my_pi_is_sent() {
    for effort in ["low", "medium", "high", "xhigh", "max"] {
        assert_eq!(effort_for("omp", effort), effort);
    }
}

/// What the page says of a hive that has the minimum `xhigh`. hive's own rules:
/// it lets in a relay whose effort is not known, unless it is `strict`.
fn asked(tool: &str, strict: bool, refused_model: bool) -> RulesCheck {
    let hive = FakeHiveClient::default();
    for effort in ["", "low", "high"] {
        let (accepted_models, reason) = match effort {
            _ if refused_model => (vec!["claude-*".to_string()], Some("some-model is not accepted")),
            "" if !strict => (vec![], None),
            "" => (vec![], Some("No reasoning effort specified")),
            _ => (vec![], Some("The effort is below this hive's floor")),
        };
        let admission = Admission {
            allowed: reason.is_none(),
            reason: reason.map(str::to_string),
            accepted_models_are_patterns: !accepted_models.is_empty(),
            accepted_models,
            min_effort: reason.map(|_| "xhigh".to_string()),
            ..Admission::default()
        };
        hive.set_admission("bees", tool, "some-model", effort, admission);
    }
    let choice = ModelChoice { tool: tool.into(), model: "some-model".into(), effort: "low".into() };
    check_hive_rules(&hive, "bees", &choice).unwrap()
}

/// The hive is asked what the relay will tell it, so the page says what happens.
#[test]
fn a_hive_with_a_minimum_is_asked_what_the_relay_will_say() {
    for tool in OWN {
        let check = asked(tool, false, false);
        assert!(check.can_start, "{tool}: the relay is let in, and the page says {:?}", check.why);

        let check = asked(tool, true, false);
        assert!(!check.can_start, "{tool}: the relay is refused, and the page says nothing");
        let why = check.why.unwrap();
        assert!(why.contains("effort xhigh or higher") && why.contains("itself"), "{tool}: {why}");
    }
    // The effort chosen for Claude Code reaches it, and is what counts.
    assert!(!asked("claude", false, false).can_start);
}

/// A hive that refuses the model names its minimum too. The page says the model.
#[test]
fn a_refused_model_is_not_called_a_missing_effort() {
    for tool in OWN {
        let why = asked(tool, false, true).why.unwrap();
        assert_eq!(why, "some-model is not accepted", "{tool}");
    }
}
