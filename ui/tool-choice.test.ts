import assert from "node:assert/strict";
import { test } from "node:test";
import { TOOLS, effortInName, toolOf } from "./ai-tool.ts";
import { EFFORT_LEVELS, modelOptions, modelsNote, rulesSummary } from "./hive-choice.ts";
import { checksFor, failingChecks } from "./setup-checks.ts";

test("Claude Code is the tool of a state that names none", () => {
  assert.equal(toolOf(null), "claude");
  assert.equal(toolOf({}), "claude");
  assert.equal(toolOf({ tool: "agy" }), "agy");
  assert.deepEqual(
    TOOLS.map((tool) => tool.name),
    [
      "claude",
      "agy",
      "bob",
      "cline",
      "codex",
      "copilot",
      "goose",
      "litellm",
      "llm-d",
      "omp",
      "openhands",
      "openrouter",
      "pi",
      "vllm",
    ],
  );
});

test("Copilot has its own names for the models of others", () => {
  const lists = {
    can_start: false,
    why: null,
    accepted_models: ["claude-opus-5-5", "claude-opus-5.5", "claude-opus-5", "gpt-6.2-sol"],
    min_effort: null,
  };
  // Copilot takes claude-opus-5.5, and does not know claude-opus-5-5.
  assert.deepEqual(modelOptions({ models: [], all_answered: true }, [lists], [], "copilot"), [
    "claude-opus-5.5",
    "claude-opus-5",
    "gpt-6.2-sol",
  ]);
});

test("an agy model's name says its effort", () => {
  assert.equal(effortInName("agy", "gemini-helium-high"), "high");
  assert.equal(effortInName("agy", "gemini-4-neon-xhigh"), "xhigh");
  assert.equal(effortInName("agy", "gemini-pro-orchestrator"), null);
  assert.equal(effortInName("agy", ""), null);
  assert.equal(effortInName("claude", "claude-model-high"), null);
  // Every level EFFORT_LEVELS names is one a model's name can end in.
  for (const level of EFFORT_LEVELS) assert.equal(effortInName("agy", `gemini-x-${level}`), level);
});

test("Claude Code's sign-in only counts when Claude Code is lent", () => {
  const signedOut = {
    container_runtime: "Ok",
    hivectl: "Ok",
    github_signin: "Ok",
    claude_signin: { Missing: { fix: "Sign in." } },
  } as const;
  assert.deepEqual(failingChecks(signedOut), ["claude_signin"]);
  assert.deepEqual(failingChecks(signedOut, "agy"), []);
  assert.deepEqual(checksFor("agy"), ["container_runtime", "hivectl", "github_signin"]);
});

test("the Model list takes the names the hive lists for the chosen tool", () => {
  const lists = {
    can_start: false,
    why: null,
    accepted_models: ["gemini-helium-high", "claude-opus-5-5", "claude-opus-5-5-high", "gpt-6"],
    min_effort: null,
  };
  const none = { models: [], all_answered: true };
  assert.deepEqual(modelOptions(none, [lists], [], "agy"), [
    "gemini-helium-high",
    "claude-opus-5-5-high",
  ]);
  assert.deepEqual(modelOptions(none, [lists], []), ["claude-opus-5-5", "claude-opus-5-5-high"]);
  assert.equal(modelsNote(null, [], "agy"), "Asking the hive which agy models it accepts…");
  assert.deepEqual(modelOptions(none, [lists], [], "codex"), ["gpt-6"]);
  assert.equal(modelsNote(null, [], "codex"), "Asking the hive which Codex models it accepts…");
  assert.equal(rulesSummary(lists, true, "codex"), "This hive accepts: gpt-6.");
  // A name to read is nobody's in particular, and other tools' names are
  // better than none.
  const others = { ...lists, accepted_models: ["Claude Opus 5", "gpt-6"] };
  assert.equal(rulesSummary(others, true, "claude"), "This hive accepts: Claude Opus 5.");
  const gemini = { ...lists, accepted_models: ["gemini-helium-high"] };
  assert.equal(rulesSummary(gemini, true, "codex"), "This hive accepts: gemini-helium-high.");
});
