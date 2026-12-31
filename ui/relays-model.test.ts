import assert from "node:assert/strict";
import { test } from "node:test";
import type { JoinedHive } from "./hive-choice.ts";
import { relaysWith, savedTool } from "./relays-model.ts";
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

test("two AI tools with one name in hivectl are told apart", () => {
  const [bees] = joined(["Scan", "docs"]).slice(1);
  const hive = { ...bees, relay_tools: { Scan: "litellm", docs: "litellm" } };
  assert.equal(savedTool("scan", hive, { scan: "openrouter" }), "openrouter");
  assert.equal(savedTool("docs", hive, { scan: "openrouter" }), "litellm");
  assert.equal(savedTool("other", hive), undefined);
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
