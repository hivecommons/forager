import assert from "node:assert/strict";
import { test } from "node:test";
import { TOOLS, effortInName, toolOf } from "./ai-tool.ts";
import { EFFORT_LEVELS, modelOptions, modelsNote } from "./hive-choice.ts";
import { checksFor, failingChecks } from "./setup-checks.ts";

test("Claude Code is the tool of a state that names none", () => {
  assert.equal(toolOf(null), "claude");
  assert.equal(toolOf({}), "claude");
  assert.equal(toolOf({ tool: "agy" }), "agy");
  assert.deepEqual(
    TOOLS.map((tool) => tool.name),
    ["claude", "agy"],
  );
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
});
