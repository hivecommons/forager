// The model and effort a hive starts with, and what is said when it refuses the
// default model.
import assert from "node:assert/strict";
import { test } from "node:test";
import { defaultRefusedText, startsWith } from "./default-model.ts";

const none = { model: "", effort: "" };
const max = { model: "claude-opus-5-5", effort: "max" };

test("a hive starts with its own values, and the defaults for the rest", () => {
  assert.deepEqual(startsWith("claude", none, max), max);
  assert.deepEqual(startsWith("claude", { model: "", effort: "low" }, max), {
    ...max,
    effort: "low",
  });
  const own = { model: "claude-sonnet-5-5", effort: "" };
  assert.equal(startsWith("claude", own, max).effort, "max");
  assert.deepEqual(startsWith("claude", own, none), { ...own, effort: "high" });
  // The name of an agy model says its effort.
  const helium = { model: "gemini-helium-medium", effort: "" };
  assert.equal(startsWith("agy", helium, max).effort, "medium");
  // Bob gets neither, whatever is saved.
  assert.deepEqual(startsWith("bob", max, max), none);
});

test("only a refusal of the default model itself asks for another", () => {
  const refused = { can_start: false, why: "No.", accepted_models: [], min_effort: null };
  const text = defaultRefusedText(max.model, "max", refused, null);
  assert.equal(
    text,
    "This hive does not accept your default model, claude-opus-5-5. Choose one for this hive.",
  );
  const says = (...args: Parameters<typeof defaultRefusedText>) => defaultRefusedText(...args);
  assert.equal(says("", "max", refused, null), null);
  assert.equal(says(max.model, "max", null, null), null);
  assert.equal(says(max.model, "max", { ...refused, can_start: true }, null), null);
  assert.equal(says(max.model, "max", { ...refused, again: "ready" }, null), null);
  // The effort is what the hive refuses.
  assert.equal(says(max.model, "low", { ...refused, min_effort: "medium" }, null), null);
  assert.notEqual(says(max.model, "max", { ...refused, min_effort: "medium" }, null), null);
  // For a tool that keeps its own effort none is known, and a hive that wants
  // to know one lists no models. One that refuses the model lists them.
  const strict = { ...refused, min_effort: "high" };
  assert.equal(says(max.model, "high", strict, null, "openrouter"), null);
  const listed = { ...strict, accepted_models: ["gpt-*"] };
  assert.notEqual(says(max.model, "high", listed, null, "openrouter"), null);
  const offer = { models: [max.model], all_answered: true };
  assert.equal(says(max.model, "low", refused, offer), null);
});
