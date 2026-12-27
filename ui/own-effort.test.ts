// AI tools that no effort chosen in Forager reaches: what the pages say of one.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { TOOLS } from "./ai-tool.ts";
import { startsWith } from "./default-model.ts";
import { modelKeptText } from "./hive-choice.ts";
import { modelText } from "./simple-view-model.ts";
import type { SimpleState } from "./simple-view-model.ts";

const model = "anthropic/claude-sonnet-5.6";

test("the window and the service agree on which tools keep their own effort", () => {
  const file = new URL("../crates/forager-core/src/tools.rs", import.meta.url);
  const own = readFileSync(file, "utf8").match(/fn takes_effort[^[]*\[([^\]]*)\]/)?.[1] ?? "";
  assert.match(own, /openrouter/);
  const names = TOOLS.filter((tool) => "ownEffort" in tool).map((tool) => tool.name);
  assert.deepEqual([...own.matchAll(/"(.*?)"/g)].map((match) => match[1]).sort(), names.sort());
});

test("a hive is asked at high for such a tool, whatever is saved", () => {
  const low = { model: "", effort: "low" };
  assert.deepEqual(startsWith("openrouter", low, { model, effort: "max" }), {
    model,
    effort: "high",
  });
  assert.equal(startsWith("claude", low, { model, effort: "max" }).effort, "low");
});

test("no page names an effort for it", () => {
  const says = (tool: string, next: string, running?: string) => {
    const relay = { status: "idle", model: running && { model: running, effort: "low" } };
    const saved = { model: next, effort: "high" };
    const state = { tool, relay: running ? relay : null, relay_model: saved };
    return modelText(state as unknown as SimpleState);
  };
  assert.equal(says("openrouter", model), `Chosen: ${model}`);
  assert.equal(says("openrouter", model, model), `Started with ${model}`);
  assert.equal(says("pi", "b/new", "a/old"), "Started with a/old (b/new from the next start)");
  assert.equal(says("claude", "claude-opus-5-5"), "Chosen: claude-opus-5-5 · effort high");

  const [picked, runs] = [
    { model: "b/new", effort: "high" },
    { model: "a/old", effort: "high" },
  ];
  assert.match(modelKeptText(picked, runs, "pi"), /now keeps its model \(a\/old\) until/);
  assert.match(modelKeptText(picked, runs), /its model and effort \(a\/old, high\) until/);
});
