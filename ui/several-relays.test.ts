import assert from "node:assert/strict";
import test from "node:test";
import {
  allRows,
  allText,
  everyRelay,
  relayNames,
  stopQuestion,
  viewOf,
  whyRelay,
} from "./several-relays.ts";
import type { AllState } from "./several-relays.ts";
import { fields, sidebarKind, sidebarLabel, sidebarName } from "./simple-view-model.ts";

const relay = { hive_name: "bees", status: "working", isolation: "podman", version: "6" };
const task = { repository: "org/app", issue_or_pr: "#5", elapsed_seconds: 600, progress: null };
const noWork = { NoWork: { action: "Wait for work to become available" } };
const state = {
  mode: "Working",
  reason: null,
  hive: { hub_url: "https://hub.example", hive_name: "bees" },
  relay,
  task,
  quota: null,
  relay_model: { model: "claude-opus-5-5", effort: "high" },
  tool: "claude",
  setup: { consent: "Ok" },
  after_task: null,
  starting: null,
  relays: [
    { name: "bees", mode: "Working", relay, task, reason: null, quota: null },
    { name: "docs", mode: "Idle", relay, task: null, reason: noWork, quota: null, role: "scanner" },
  ],
  relay_roles: { docs: "scanner" },
} as unknown as AllState;
const alone = { ...state, relays: [state.relays![0]] } as AllState;
const [own, docs] = state.relays!;

test("the page has parts once the hive has more than its own relay", () => {
  assert.deepEqual(relayNames(state), ["bees", "docs"]);
  assert.deepEqual(relayNames(alone), []);
  assert.deepEqual(relayNames(null), []);
  assert.deepEqual(relayNames({ ...state, hive: null } as AllState), []);
  assert.deepEqual(everyRelay(alone), ["bees"]);
  // A saved one too, whether it runs or not, and always at its place.
  const joined = [{ name: "Bees", relays: ["Scan", "docs"] }] as never;
  assert.deepEqual(relayNames(alone, joined), ["bees", "Scan", "docs"]);
  const row = { ...docs, name: "scan" };
  const runs = { ...state, relays: [own, docs, row, { ...docs, name: "docs.2" }] } as AllState;
  assert.deepEqual(relayNames(runs, joined), ["bees", "scan", "docs", "docs.2"]);
});

test("a named relay is shown with what is its own, not the hive's", () => {
  const saved = { model: "gpt-6.2-sol", effort: "medium" };
  const hive = { name: "bees", relay_tools: { docs: "codex" }, relay_models: { docs: saved } };
  const joined = [hive] as never;
  const view = viewOf(state, "docs", joined);
  assert.equal(view.mode, "Idle");
  assert.equal(view.task, null);
  assert.deepEqual(view.relay_model, saved);
  assert.equal(viewOf(state, "docs", []).relay_model, null);
  assert.equal(view.relay_role, "scanner");
  assert.equal((view as { tool?: string }).tool, "codex");
  assert.deepEqual(view.relays, []);
});

const role = (row: { facts: { label: string; value: string }[] }) =>
  row.facts.find(({ label }) => label === "Role")?.value;

test("each relay has a row with its task, time, role and buttons", () => {
  const [first, second] = allRows(state, 60);
  assert.equal(first.label, "Working");
  assert.equal(first.detail, "org/app #5");
  assert.equal(first.time, "11 min");
  assert.deepEqual([first.pause, first.stop, first.start], ["Pause", true, null]);
  assert.equal(second.label, "Idle");
  assert.equal(
    second.detail,
    "No work available from the hive. Wait for work to become available.",
  );
  assert.equal(role(second), "scanner");
});

test("the hive's own relay can be started from its row, one start at a time", () => {
  const stopped = { ...state, mode: "Idle", relay: null, task: null, relays: [docs] } as AllState;
  const [row] = allRows(stopped);
  assert.deepEqual(
    [row.label, row.detail, row.start, row.stop],
    ["Not running", "", "Start", false],
  );
  const [pressed] = allRows(stopped, 0, "bees");
  assert.deepEqual([pressed.label, pressed.kind, pressed.start], ["Starting…", "working", null]);
  // It says why it ended, unless it was stopped.
  const taken = { ...stopped, reason: { TasksTaken: { tasks: 3, action: "Choose Start" } } };
  assert.equal(allRows(taken as AllState)[0].detail, "Took its 3 new tasks.");
  const other = { ...stopped, starting: { relay: "docs-2", downloading: true, since: 1 } };
  assert.equal(allRows(other as AllState)[0].wait, true);
  const missing = { ...stopped, setup: { consent: { Missing: { fix: "x" } } } } as never;
  assert.deepEqual(allRows(missing)[0].step, { href: "consent.html", words: "Review consent" });
});

test("a stop that waits is said of the relay that finishes its task", () => {
  const waits = {
    ...state,
    after_task: "Stop",
    relays: [
      // "No new tasks" is on for it: it finishes its task, and goes on.
      { ...own, mode: "Draining", reason: noWork },
      { ...docs, mode: "Draining", task, after_task: "Stop" },
      {
        ...docs,
        name: "scan",
        mode: "NeedsAttention",
        reason: { AgySignInNeeded: { action: "" } },
      },
    ],
  } as AllState;
  const [first, second, third] = allRows(waits);
  assert.equal(first.pause, "Pause");
  assert.equal(viewOf(waits, "bees", []).after_task, null);
  assert.equal(viewOf(waits, "docs", []).after_task, "Stop");
  assert.equal(second.busy, true);
  assert.equal(viewOf(waits, "scan", []).after_task, null);
  assert.doesNotMatch(third.detail, /when its task is done/);
  const said = (state: AllState) => allText(state, allRows(state)).detail;
  assert.equal(said(waits), "One relay stops when its task is done. The others keep going.");
  const all = waits.relays!.map((row) => ({ ...row, after_task: "Stop" }));
  assert.equal(
    said({ ...waits, relays: all } as AllState),
    "Forager stops contributing when the current task is done.",
  );
});

test("the foot of the sidebar counts the relays that work, and shows trouble first", () => {
  assert.equal(sidebarLabel(state), "1 of 2 working");
  assert.equal(sidebarKind(state, true), "working");
  assert.equal(sidebarLabel(alone), "Working");
  const trouble = { ...state, relays: [own, { ...docs, mode: "NeedsAttention" }] } as AllState;
  assert.equal(sidebarKind(trouble, true), "attention");
});

test("the foot of the sidebar names an added relay that starts", () => {
  // The hive's own relay failed to start before.
  const failed = { ...alone, mode: "NeedsAttention", relay: null, task: null, relays: [] };
  const starting = { relay: "docs", downloading: false, since: 1 };
  const starts = { ...failed, starting } as unknown as AllState;
  assert.deepEqual(
    [sidebarLabel(starts), sidebarKind(starts, false), sidebarName(starts)],
    ["Starting…", "working", "docs"],
  );
  const downloads = { ...starts, starting: { ...starting, relay: "docs.2", downloading: true } };
  assert.equal(sidebarLabel(downloads), "Downloading…");
  assert.equal(sidebarName(downloads), "docs 2");
  const done = { ...starts, starting: null };
  assert.deepEqual(
    [sidebarLabel(done), sidebarKind(done, false), sidebarName(done)],
    ["Needs attention", "attention", "bees"],
  );
  // Beside others that run it counts as one that works.
  const third = { ...state, starting: { ...starting, relay: "scan" } } as AllState;
  assert.equal(sidebarLabel(third), "2 of 3 working");
  assert.equal(sidebarName(third), "bees");
  const again = { ...state, relays: [own], ended: [{ ...docs, mode: "NeedsAttention" }], starting };
  assert.equal(sidebarLabel(again as never), "2 of 2 working");
  assert.equal(sidebarKind(again as never, true), "working");
});

test("the words of a stop say which relays stop", () => {
  assert.equal(stopQuestion("docs", 1).heading, "Stop docs?");
  assert.match(stopQuestion("docs", 1).what, /The other relays keep going/);
  assert.equal(stopQuestion("bees", 1, true).heading, "Stop contributing?");
  assert.match(stopQuestion("bees", 1, true).what, /keeps running without a relay/);
  assert.equal(stopQuestion(null, 2).finish, "Finish the current tasks, then stop");
});

test("a hive whose name ends as a copy's does keeps its name", () => {
  const hive = { ...state.hive!, hive_name: "hive-v1.2" };
  const copy = { ...docs, name: "hive-v1.2.2" };
  const dotted = {
    ...state,
    hive,
    relays: [{ ...own, name: "hive-v1.2" }, docs, copy],
  } as AllState;
  assert.deepEqual(
    allRows(dotted).map((row) => row.shown),
    ["hive-v1.2", "hive-v1.2 2", "docs"],
  );
  assert.deepEqual(viewOf(dotted, "hive-v1.2.2", []).relay_model, state.relay_model);
  assert.equal(stopQuestion("hive-v1.2", 1, false, ["hive-v1.2"]).heading, "Stop hive-v1.2?");
});

test("a relay's page has the role it runs with and the one saved since, the list the first", () => {
  const roles = { ...state, relay_role: "reviewer", relay_roles: { docs: "reviewer" } } as AllState;
  const running = { ...docs, relay: { ...relay, role: "scanner" } };
  const view = viewOf({ ...roles, relays: [own, running] } as AllState, "docs", []);
  const field = fields(view).find((field) => field.key === "role");
  assert.equal(field?.value, "scanner (reviewer from the next start)");
  const [first, second] = allRows({ ...roles, relays: [own, running] } as AllState);
  assert.equal(role(second), "scanner");
  // The hive's own relay was started without a role.
  assert.equal(role(first), "None: general work");
});

test("a stop that waits does not hide that the relay's status cannot be read", () => {
  const reason = { RelayStatusUnreadable: { action: "Wait a minute" } };
  const waits = { ...docs, mode: "Draining", task, reason, after_task: "Stop" };
  const why = (row: object) =>
    whyRelay(viewOf({ ...state, relays: [own, row] } as unknown as AllState, "docs", []));
  assert.match(
    why(waits),
    /^This relay stops when its task is done\. Cannot read the relay's status.*\. To go on instead, choose Keep contributing\.$/,
  );
  assert.equal(
    why({ ...waits, reason: noWork }),
    "This relay stops when its task is done. To go on instead, choose Keep contributing.",
  );
});

test("a relay that counts no tasks says that it has no limit on them", () => {
  const hive = (tool: string) => [{ name: "bees", relay_tools: { docs: tool } }] as never;
  const quota = (tool: string, row: object = docs) => {
    const view = viewOf(
      { ...state, relays: [own, row] } as unknown as AllState,
      "docs",
      hive(tool),
    );
    return fields(view).find((field) => field.key === "quota")?.value;
  };
  assert.equal(quota("pi"), "No limit on new tasks");
  assert.equal(quota("claude"), "Not measured yet");
  const counted = { ...docs, relay: { ...relay, tasks: { taken: 1, limit: 3 } } };
  assert.equal(quota("pi", counted), "Took 1 of 3 new tasks");
});

test("while Forager quits no row has Stop", () => {
  const quits = { ...state, after_task: "Quit" } as AllState;
  assert.deepEqual(
    allRows(quits).map((row) => row.stop),
    [false, false],
  );
});

test("the time of a paused task stands still in the list", () => {
  const paused = { ...own, name: "docs", mode: "Paused" };
  const [first, second] = allRows({ ...state, relays: [own, paused] } as AllState, 300);
  assert.equal(first.time, "15 min");
  assert.equal(second.time, "10 min");
});

test("a copy of the hive's own relay has its AI tool and model", () => {
  const copy = { ...docs, name: "bees.2" };
  const view = viewOf({ ...state, relays: [own, copy] } as AllState, "bees.2", []);
  assert.equal(view.tool, "claude");
  assert.deepEqual(view.relay_model, state.relay_model);
});

test("the card above the relays counts them, and says what each does", () => {
  const said = (state: AllState, joined: never = [] as never) =>
    allText(state, allRows(state, 0, null, joined));
  assert.deepEqual(said(state), {
    title: "1 of 2 relays is working",
    detail: "bees is working for bees.",
  });
  const waiting = { ...state, mode: "Idle", task: null, reason: noWork } as AllState;
  assert.deepEqual(said(waiting), {
    title: "2 of 2 relays are running",
    detail: "No relay has a task right now.",
  });
  const paused = { ...waiting, relays: [own, { ...docs, mode: "Paused" }] } as AllState;
  assert.equal(said(paused).detail, "docs is paused.");
  const stopped = { ...state, mode: "Idle", relay: null, task: null, relays: [] } as AllState;
  const joined = [{ name: "bees", relays: ["docs", "scan"] }] as never;
  assert.deepEqual(said(stopped, joined), {
    title: "No relay is running",
    detail: "Start a relay below to work for bees.",
  });
  const starting = { relay: "docs", downloading: false, since: 1 };
  assert.deepEqual(said({ ...stopped, starting } as AllState, joined), {
    title: "A relay is starting",
    detail: "docs is starting.",
  });
});

test("the hive's own relay runs the tool that hivectl has saved for the hive", () => {
  const facts = (tools?: string[], more: object = {}) =>
    allRows({ ...alone, relay: null, task: null, mode: "Idle", ...more } as AllState, 0, null, [
      { name: "bees", relays: ["docs"], own_tools: tools },
    ] as never)[0].facts.map(({ value }) => value);
  const none = "None: general work";
  const model = "claude-opus-5-5 · effort high";
  assert.deepEqual(facts(), ["Claude Code", model, none]);
  assert.deepEqual(facts(["omp"]), ["Oh My Pi (saved for this hive)", none]);
  assert.deepEqual(facts(["claude"]), ["Claude Code (saved for this hive)", model, none]);
  // hivectl has one name for these.
  assert.match(facts(["litellm", "vllm"])[0], /^LiteLLM or vLLM /);
});

test("only a saved relay that does not run, nor a copy of it, can be removed", () => {
  const joined = [{ name: "bees", relays: ["Docs", "scan", "night"] }] as never;
  const copy = { ...docs, name: "scan.2" };
  const rows = allRows({ ...state, relays: [own, docs, copy] } as AllState, 0, null, joined);
  assert.deepEqual(
    rows.filter((row) => row.remove).map((row) => row.name),
    ["night"],
  );
  assert.deepEqual(
    rows.map((row) => row.about),
    [
      "The hive's own relay",
      "A relay you added",
      "A relay you added",
      "Copy 2 of scan",
      "A relay you added",
    ],
  );
});
