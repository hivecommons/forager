import assert from "node:assert/strict";
import test from "node:test";
import { allRows, relayNames, stopAllText, stopQuestion, viewOf } from "./several-relays.ts";
import type { AllState } from "./several-relays.ts";
import { sidebarKind, sidebarLabel } from "./simple-view-model.ts";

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
  assert.equal(stopAllText(waits), "One relay stops when its task is done. The others keep going.");
  const all = waits.relays!.map((row) => ({ ...row, after_task: "Stop" }));
  assert.equal(
    stopAllText({ ...waits, relays: all } as AllState),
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

test("the words of a stop say which relays stop", () => {
  assert.equal(
    stopAllText(state),
    "Stop both relays. You choose whether running tasks finish first.",
  );
  assert.equal(stopQuestion("docs", 1).heading, "Stop docs?");
  assert.match(stopQuestion("docs", 1).what, /The other relays keep going/);
  assert.equal(stopQuestion("bees", 1, true).heading, "Stop contributing?");
  assert.match(stopQuestion("bees", 1, true).what, /keeps running without a relay/);
  assert.equal(stopQuestion(null, 2).finish, "Finish the current tasks, then stop");
});
