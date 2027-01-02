import assert from "node:assert/strict";
import test from "node:test";
import { allRows, relayNames, stopQuestion, viewOf, whyRelay } from "./several-relays.ts";
import type { AllState } from "./several-relays.ts";
import { afterTaskText } from "./relay-status.ts";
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

test("the page has parts only while a named relay runs", () => {
  assert.deepEqual(relayNames(state), ["bees", "docs"]);
  assert.deepEqual(relayNames(alone), []);
  assert.deepEqual(relayNames(null), []);
  assert.deepEqual(relayNames({ ...state, hive: null } as AllState), []);
});

test("a relay that is only starting is one of the hive's relays", () => {
  // The hive's own relay runs and an added one starts: Stop of the own relay
  // must name it and leave the other start alone, so the page has a part for
  // a relay that is only starting.
  const starts = {
    ...state,
    starting: { relay: "scan", downloading: false, since: 1 },
  } as AllState;
  assert.deepEqual(relayNames(starts), ["bees", "docs", "scan"]);
  // Its start is the hive's own relay's: no part of its own.
  const ownStarts = {
    ...alone,
    starting: { relay: "bees", downloading: false, since: 1 },
  } as AllState;
  assert.deepEqual(relayNames(ownStarts), []);
  // A starting relay that also has a row, or whose name only differs in
  // case, is still one relay.
  const rows = {
    ...state,
    relays: [own, docs, { ...docs, name: "Scan" }],
    starting: { relay: "scan", downloading: true, since: 1 },
  } as AllState;
  assert.deepEqual(relayNames(rows), ["bees", "docs", "Scan"]);
  // Its row says only that it starts, and offers nothing that needs a relay.
  const [scan] = allRows(starts).filter((row) => row.name === "scan");
  assert.equal(scan.label, "Starting…");
  assert.equal(scan.detail, "");
  assert.deepEqual([scan.pause, scan.stop, scan.start], [null, false, null]);
  assert.equal(viewOf(starts, "scan", []).mode, "Idle");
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

test("each relay has a row with its task, time, role and buttons", () => {
  const [first, second] = allRows(state, 60);
  assert.equal(first.label, "Working");
  assert.equal(first.detail, "org/app · #5");
  assert.equal(first.note, "Running for 11 min");
  assert.deepEqual([first.pause, first.stop, first.start], ["Pause", true, null]);
  assert.equal(second.label, "Idle");
  assert.equal(
    second.detail,
    "No work available from the hive. Wait for work to become available.",
  );
  assert.equal(second.note, "Role: scanner");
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

test("a relay that hivectl brings back has a row that says so", () => {
  // The service reports such a relay as starting, with the mode Idle.
  const coming = {
    ...state,
    mode: "Idle",
    task: null,
    relay: { ...relay, status: "starting" },
    relays: [{ ...own, mode: "Idle", task: null, relay: { ...relay, status: "starting" } }, docs],
  } as AllState;
  const [row, added] = allRows(coming);
  assert.deepEqual([row.label, row.kind], ["Starting…", "working"]);
  // Pause cannot reach a container that is not there; Stop is what works.
  assert.equal(row.pause, null);
  assert.equal(row.stop, true);
  assert.equal(row.start, null);
  assert.equal(added.label, "Idle");
  // The page of that relay says it too.
  assert.equal(whyRelay(viewOf(coming, "bees", [])), "The relay is starting again.");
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
  // The summary card says it while the stop waits.
  assert.equal(
    afterTaskText(waits),
    "One relay stops when its task is done. The others keep going.",
  );
  const all = waits.relays!.map((row) => ({ ...row, after_task: "Stop" }));
  assert.equal(
    afterTaskText({ ...waits, relays: all } as AllState),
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
  // The page of all the relays has no "Start contributing": their cards start
  // them again.
  assert.match(stopQuestion(null, 2).what, /choose Start on a relay's card on this page/);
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
  const role = fields(view).find((field) => field.key === "role");
  assert.equal(role?.value, "scanner (reviewer from the next start)");
  const [first, second] = allRows({ ...roles, relays: [own, running] } as AllState);
  assert.equal(second.note, "Role: scanner");
  // The hive's own relay was started without a role.
  assert.equal(first.note, "Running for 10 min");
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
  assert.equal(first.note, "Running for 15 min");
  assert.equal(second.note, "Running for 10 min");
});

test("a copy of the hive's own relay has its AI tool and model", () => {
  const copy = { ...docs, name: "bees.2" };
  const view = viewOf({ ...state, relays: [own, copy] } as AllState, "bees.2", []);
  assert.equal(view.tool, "claude");
  assert.deepEqual(view.relay_model, state.relay_model);
});
