import assert from "node:assert/strict";
import { test } from "node:test";
import type { JoinedHive } from "./hive-choice.ts";
import { actionLabel, hasTask, relayPageRows, relaysWith } from "./relays-model.ts";
import type { RelaysPageState } from "./relays-model.ts";
import { keepPrefill, suggestedName, takePrefill } from "./relay-prefill.ts";

// State as the service serializes it.
const state = (rest: string): RelaysPageState =>
  JSON.parse(`{ "mode": "Idle", "reason": null, "relay": null,
    "hive": { "hub_url": "https://hub.example", "hive_name": "bees" }, ${rest} }`);

const joined = (relays?: string[]): JoinedHive[] => [
  { name: "wasps", hub: "", active: false, disabled: false, relays: ["wasps-scan"] },
  { name: "bees", hub: "", active: true, disabled: false, ...(relays ? { relays } : {}) },
];

const task =
  '{ "repository": "owner/repo", "issue_or_pr": "#1", "elapsed_seconds": 10, "progress": null }';

const named = (name: string, mode: string, withTask: boolean) =>
  `{ "name": "${name}", "mode": "${mode}", "relay": null, "reason": null, "quota": null,
     "task": ${withTask ? task : "null"}, "role": "scanner" }`;

test("without a chosen hive there is no row", () => {
  assert.deepEqual(relayPageRows({ mode: "Idle", reason: null, relay: null }, joined()), []);
});

test("the hive's own relay comes first and has no action here", () => {
  const [own] = relayPageRows(state('"relays": []'), joined());
  assert.deepEqual(own, { name: "bees", own: true, text: "Not running.", actions: [] });
});

test("a relay the chosen hive has saved can be started or removed, and shows its role", () => {
  const rows = relayPageRows(
    state('"relay_roles": { "bees-review": "reviewer" }'),
    joined(["Bees-Review", "bees-scan"]),
  );
  assert.deepEqual(rows.slice(1), [
    {
      name: "Bees-Review",
      own: false,
      text: "Not started by Forager (role: reviewer)",
      actions: ["start", "remove"],
    },
    {
      name: "bees-scan",
      own: false,
      text: "Not started by Forager",
      actions: ["start", "remove"],
    },
  ]);
});

test("a relay whose copy still runs cannot be removed, which would end the copy's task", () => {
  const rows = relayPageRows(
    state(`"relays": [${named("docs.2", "Working", true)}]`),
    joined(["Docs", "scan"]),
  );
  const offered = Object.fromEntries(rows.map((row) => [row.name, row.actions]));
  assert.deepEqual(offered.Docs, ["start"]);
  assert.deepEqual(offered.scan, ["start", "remove"]);
});

test("two AI tools with one name in hivectl are told apart", () => {
  const [bees] = joined(["Scan", "docs"]).slice(1);
  const hives = [{ ...bees, relay_tools: { Scan: "litellm", docs: "litellm" } }];
  const rows = relayPageRows(state('"relay_tools": { "scan": "openrouter" }'), hives);
  assert.deepEqual(
    rows.slice(1).map((row) => row.text),
    ["OpenRouter: Not started by Forager", "LiteLLM: Not started by Forager"],
  );
});

test("a relay without a record keeps the tool the service has for hivectl's name", () => {
  const [bees] = joined(["old", "Own"]).slice(1);
  const hives = [{ ...bees, relay_tools: { old: "openrouter", Own: "openrouter" } }];
  const rows = relayPageRows(state('"relay_tools": { "own": "litellm" }'), hives);
  assert.deepEqual(
    rows.slice(1).map((row) => row.text),
    ["OpenRouter: Not started by Forager", "LiteLLM: Not started by Forager"],
  );
});

test("a running relay is listed once, whatever the case hivectl saved its name in", () => {
  const rows = relayPageRows(
    state(`"relays": [${named("bees-scan", "Working", true)}]`),
    joined(["Bees-Scan"]),
  );
  assert.deepEqual(rows.slice(1), [
    {
      name: "bees-scan",
      own: false,
      text: "Working (role: scanner) — owner/repo #1",
      actions: ["pause", "finish", "stop"],
    },
  ]);
});

test("each state offers only what the service accepts in it", () => {
  const actions = (mode: string, withTask: boolean) =>
    relayPageRows(state(`"relays": [${named("bees-scan", mode, withTask)}]`), joined())[1].actions;
  assert.deepEqual(actions("Idle", false), ["pause", "stop"]);
  assert.deepEqual(actions("Paused", true), ["resume", "finish", "stop"]);
  // It is finishing its task already; a pause is refused meanwhile.
  assert.deepEqual(actions("Draining", true), ["stop"]);
  assert.deepEqual(actions("NeedsAttention", false), ["pause", "stop"]);
});

test("Stop says that it hands a running task back", () => {
  const working = state(`"relays": [${named("bees-scan", "Working", true)}]`);
  assert.equal(actionLabel("stop", hasTask(working, "bees-scan")), "Hand the task back and stop");
  const idle = state(`"relays": [${named("bees-scan", "Idle", false)}]`);
  assert.equal(actionLabel("stop", hasTask(idle, "bees-scan")), "Stop");
});

test("a relay for a tool counts as running when only a copy of it runs or starts", () => {
  const [bees] = joined(["Docs", "scan", "other"]).slice(1);
  const hives = [{ ...bees, relay_tools: { Docs: "claude", scan: "claude", other: "codex" } }];
  const running = state(`"relays": [${named("docs.2", "Working", true)}]`);
  assert.deepEqual(relaysWith(running, hives, "claude"), [
    { name: "Docs", running: true },
    { name: "scan", running: false },
  ]);
  const starting = state('"starting": { "relay": "scan", "downloading": false, "since": 1 }');
  assert.deepEqual(relaysWith(starting, hives, "claude")[1], { name: "scan", running: true });
});

test("the name suggested for a relay is one a relay may have, and not taken", () => {
  assert.equal(suggestedName("Bees.example", "claude", []), "bees-example-claude");
  assert.equal(suggestedName("bees", "claude", ["Bees-Claude", "bees-claude-2"]), "bees-claude-3");
  const long = suggestedName("b".repeat(80), "claude", []);
  assert.equal(long, `${"b".repeat(57)}-claude`);
});

test("the carried choices are taken once, and one that does not parse is none", () => {
  const kept = new Map<string, string>();
  Object.assign(globalThis, {
    sessionStorage: {
      getItem: (key: string) => kept.get(key) ?? null,
      setItem: (key: string, value: string) => void kept.set(key, value),
      removeItem: (key: string) => void kept.delete(key),
    },
  });
  keepPrefill({
    hive: "bees",
    name: "bees-claude",
    role: "",
    tool: "claude",
    model: "",
    effort: "",
    typed: false,
  });
  assert.deepEqual(takePrefill(), {
    hive: "bees",
    name: "bees-claude",
    role: "",
    tool: "claude",
    model: "",
    effort: "",
    typed: false,
  });
  assert.equal(takePrefill(), null, "the choices are not carried a second time");
  sessionStorage.setItem("forager-relay-prefill", "{ not the prefill");
  assert.equal(takePrefill(), null, "a value that does not parse is no prefill");
});
