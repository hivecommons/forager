import assert from "node:assert/strict";
import { test } from "node:test";
import { limitsCard, noModelText, settingsOf, settingsSavedText } from "./relay-settings-model.ts";
import type { SettingsState } from "./relay-settings-model.ts";

const relay = { hive_name: "bees", status: "working", isolation: "podman" };
const state = {
  mode: "Working",
  reason: null,
  task: null,
  quota: null,
  hive: { hub_url: "https://hub.example", hive_name: "bees" },
  relay,
  relays: [{ name: "Docs", mode: "Idle", relay, task: null, reason: null, quota: null }],
  tool: "claude",
  relay_role: "scanner",
  relay_roles: { docs: "reviewer" },
  hive_model: { model: "", effort: "" },
  default_model: { model: "claude-opus-5-5", effort: "high" },
  default_limits: { memory_gb: 6 },
  hive_limits: { cpus: 3 },
  relay_limits: { docs: { memory_gb: 8 } },
  relay_copies: { docs: 3 },
  started_limits: { bees: { memory_gb: 6, cpus: 3 }, docs: { memory_gb: 7, cpus: 3 } },
} as unknown as SettingsState;
const joined = [
  {
    name: "bees",
    hub: "",
    active: true,
    disabled: false,
    relays: ["Docs", "scan"],
    relay_tools: { Docs: "codex" },
    relay_models: { Docs: { model: "gpt-6.2-sol", effort: "medium" } },
  },
];

test("the hive's own relay has the defaults to follow, a named one its hive's limits", () => {
  const own = settingsOf(state, joined, "bees")!;
  assert.equal(own.own, true);
  assert.equal(own.role, "scanner");
  assert.deepEqual(own.limits, { cpus: 3 });
  assert.deepEqual(own.base, { memory_gb: 6, cpus: 2 });
  assert.equal(noModelText(own), "Default (claude-opus-5-5)");

  const docs = settingsOf(state, joined, "docs")!;
  assert.deepEqual(
    [docs.name, docs.own, docs.tool, docs.role, docs.running],
    ["Docs", false, "codex", "reviewer", true],
  );
  assert.deepEqual(docs.model, { model: "gpt-6.2-sol", effort: "medium" });
  assert.deepEqual(docs.limits, { memory_gb: 8 });
  assert.deepEqual(docs.base, { memory_gb: 6, cpus: 3 });
});

test("the copies of a relay count, and have its limits", () => {
  const copy = { name: "Docs.2", mode: "Idle", relay, task: null, reason: null, quota: null };
  const several = { ...state, relays: [...state.relays!, copy] } as SettingsState;
  const docs = settingsOf(several, joined, "docs")!;
  assert.deepEqual([docs.copies, docs.copiesNow], [3, 2]);
  const own = settingsOf(several, joined, "bees")!;
  assert.deepEqual([own.copies, own.copiesNow], [1, 1]);
  // It was started with other limits than its relay has now.
  const started_limits = { "docs.2": { memory_gb: 5 } };
  assert.deepEqual(limitsCard({ ...several, started_limits }, "Docs.2"), {
    memory: "5 GB memory",
    cpus: "2 CPUs",
    next: "From the next start: 8 GB, 3 CPUs",
  });
});

test("a relay without a model in hivectl's answer, and one the hive does not have", () => {
  const scan = settingsOf(state, joined, "scan")!;
  assert.deepEqual([scan.model.model, scan.running], ["", false]);
  assert.equal(noModelText(scan), "As saved in hivectl");
  assert.equal(settingsOf(state, joined, "other"), null);
  assert.equal(settingsOf({ ...state, hive: null }, joined, "bees"), null);
});

test("the limits are those a relay was started with, and what comes next", () => {
  assert.deepEqual(limitsCard(state, "bees"), { memory: "6 GB memory", cpus: "3 CPUs", next: "" });
  assert.deepEqual(limitsCard(state, "Docs"), {
    memory: "7 GB memory",
    cpus: "3 CPUs",
    next: "From the next start: 8 GB, 3 CPUs",
  });
  // Nobody knows what a relay has that this service did not start.
  assert.equal(limitsCard({ ...state, started_limits: {} }, "bees"), null);
  const stopped = { ...state, relay: null, started_limits: {}, default_limits: {} };
  assert.deepEqual(limitsCard({ ...stopped, hive_limits: { cpus: 1 } }, "bees"), {
    memory: "4 GB memory",
    cpus: "1 CPU",
    next: "",
  });
});

test("what is saved for a relay that runs waits for its next start", () => {
  const docs = settingsOf(state, joined, "docs")!;
  assert.match(
    settingsSavedText(docs),
    /^Saved for Docs\. .* until it is stopped and started again/,
  );
  assert.equal(
    settingsSavedText({ ...docs, running: false }),
    "Saved for Docs. Used when it starts.",
  );
});
