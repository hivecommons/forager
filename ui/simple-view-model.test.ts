import assert from "node:assert/strict";
import { test } from "node:test";
import { readFileSync } from "node:fs";
import {
  announcement,
  bannerKind,
  bannerLabel,
  fields,
  formatElapsed,
  modeLabel,
  pauseControl,
  quitProblem,
  quitWhat,
  quotaText,
  sidebarKind,
  sidebarLabel,
  statusKind,
  whyLine,
  windowTitle,
  withToolName,
} from "./simple-view-model.ts";
import type { Mode, SimpleState } from "./simple-view-model.ts";

const MODES: Mode[] = ["Working", "Draining", "Paused", "Idle", "NeedsAttention"];

// State as the service serializes it.
const working = (): SimpleState =>
  JSON.parse(`{
    "mode": "Working",
    "reason": null,
    "hive": { "hub_url": "https://hub.example", "hive_name": "example-hive" },
    "relay": { "hive_name": "example-hive", "status": "working", "isolation": "podman", "version": "6.0.0" },
    "task": { "repository": "example-org/example-repo", "issue_or_pr": "#123", "elapsed_seconds": 1080, "progress": "Running the tests" },
    "quota": { "tool": "Claude Code", "percent_remaining": 62, "reserve_percent": 20, "window_reset_seconds": null }
  }`);

const value = (state: SimpleState, key: string, since = 0) =>
  fields(state, since).find((f) => f.key === key)?.value;

test("a running task shows its hive, repository, task and running time", () => {
  const state = working();
  assert.equal(value(state, "hive"), "example-hive");
  assert.equal(value(state, "repository"), "example-org/example-repo");
  assert.equal(value(state, "task"), "#123");
  assert.equal(value(state, "elapsed"), "18 min");
  assert.equal(value(state, "tool"), "Claude Code");
  assert.equal(value(state, "isolation"), "Container (podman)");
  assert.equal(value(state, "quota"), "62% left · stops at your 20% reserve");
});

test("the running time counts on between snapshots, but not while paused", () => {
  const state = working();
  assert.equal(value(state, "elapsed", 120), "20 min");
  state.mode = "Paused";
  assert.equal(value(state, "elapsed", 120), "18 min");
});

test("a bare issue number reads as #number, and no row is about progress", () => {
  const state = working();
  state.task = { ...state.task!, issue_or_pr: "45", progress: null };
  assert.equal(value(state, "task"), "#45");
  assert.equal(value(state, "progress"), undefined);
});

test("with no task the rows say so", () => {
  const state = { ...working(), mode: "Idle" as Mode, task: null, quota: null };
  assert.equal(value(state, "task"), "No task");
  assert.equal(value(state, "elapsed"), "—");
  assert.equal(value(state, "quota"), "Not measured yet");
});

test("running times read in words", () => {
  assert.equal(formatElapsed(0), "less than a minute");
  assert.equal(formatElapsed(59), "less than a minute");
  assert.equal(formatElapsed(60), "1 min");
  assert.equal(formatElapsed(3600), "1 h");
  assert.equal(formatElapsed(3900), "1 h 5 min");
  assert.equal(quotaText(null), "Not measured yet");
});

test("working, paused, idle and needs-attention are told apart in words and kind", () => {
  const kinds = new Set(MODES.map((mode) => statusKind(mode, true)));
  assert.deepEqual([...kinds].sort(), ["attention", "idle", "paused", "working"]);
  assert.equal(new Set(MODES.map(modeLabel)).size, MODES.length);
  // The same words forager-core puts in the window title.
  assert.equal(windowTitle("Working"), "Forager — Working");
  assert.equal(windowTitle("NeedsAttention"), "Forager — Needs attention");
  assert.equal(windowTitle("Draining"), "Forager — Finishing the current task");
});

test("draining with nothing to finish shows the idle kind", () => {
  assert.equal(statusKind("Draining", true), "working");
  assert.equal(statusKind("Draining", false), "idle");
});

test("the why line gives the reason, or a plain line for idle", () => {
  const state = { ...working(), mode: "Idle" as Mode, task: null };
  assert.equal(whyLine(state), "Waiting for a task from the hive.");
  state.reason = { QuotaReserveReached: { action: "Work will resume after your quota resets" } };
  assert.equal(
    whyLine(state),
    "Quota reserve reached; waiting for reset. Work will resume after your quota resets.",
  );
  assert.equal(whyLine(working()), "");
});

test("state changes are announced once, clock ticks are not", () => {
  const first = working();
  assert.equal(announcement(null, first), "Forager: Working. example-org/example-repo #123.");
  assert.equal(
    announcement(first, { ...working(), task: { ...first.task!, elapsed_seconds: 2000 } }),
    null,
  );
  const paused: SimpleState = {
    ...working(),
    mode: "Paused",
    reason: { Paused: { action: "Click Resume to continue" } },
  };
  assert.equal(
    announcement(first, paused),
    "Forager: Paused. Paused by you. Click Resume to continue.",
  );
  const needsAttention: SimpleState = {
    ...working(),
    mode: "NeedsAttention",
    task: null,
    reason: { LoginExpired: { which: "github", action: "Sign in to GitHub again from the app" } },
  };
  const consentNeeded: SimpleState = {
    ...needsAttention,
    reason: { ConsentNeeded: { action: "Review and confirm the consent statement" } },
  };
  assert.equal(
    announcement(needsAttention, consentNeeded),
    "Forager: Needs attention. Consent required before starting work. Review and confirm the consent statement.",
  );
  assert.equal(announcement(consentNeeded, { ...consentNeeded }), null);
});

test("Pause resumes when paused and waits for a relay", () => {
  assert.deepEqual(pauseControl(working()), { label: "Pause", disabled: false });
  assert.deepEqual(pauseControl({ ...working(), mode: "Paused" }), {
    label: "Resume",
    disabled: false,
  });
  assert.deepEqual(pauseControl({ ...working(), relay: null }), { label: "Pause", disabled: true });
});

test("a relay that hivectl brings back is said to be starting, not idle", () => {
  // The state the service sends while the relay's supervisor starts a new
  // container, as an update hivectl makes by itself does: the mode is Idle
  // and nothing is known of a task or a quota reading.
  const coming: SimpleState = {
    ...working(),
    mode: "Idle",
    task: null,
    quota: null,
    relay: { ...working().relay!, status: "starting", isolation: "" },
  };
  assert.equal(bannerLabel(coming), "Starting…");
  assert.equal(bannerKind(coming, false), "working");
  assert.equal(whyLine(coming), "The relay is starting again.");
  // Pause cannot reach a container that is not there.
  assert.deepEqual(pauseControl(coming), { label: "Pause", disabled: true });
  assert.equal(sidebarLabel(coming), "Starting…");
  assert.equal(sidebarKind(coming, false), "working");
  // Once it runs again, the page says what it does again.
  const back = { ...coming, relay: { ...coming.relay!, status: "ready", isolation: "podman" } };
  assert.equal(bannerLabel(back), "Idle");
  assert.equal(whyLine(back), "Waiting for a task from the hive.");
  assert.deepEqual(pauseControl(back), { label: "Pause", disabled: false });
});

test("status surfaces agree with the shared Rust and TypeScript fixture", () => {
  const rows = JSON.parse(
    readFileSync(new URL("../tests/fixtures/status-modes.json", import.meta.url), "utf8"),
  );
  assert.deepEqual(
    [...new Set(rows.map((row: { mode: Mode }) => row.mode))].sort(),
    [...MODES].sort(),
  );
  for (const { mode, task, kind, label } of rows) {
    assert.equal(statusKind(mode, task), kind);
    assert.equal(modeLabel(mode), label);
  }
});

test("with No new tasks on, the why line says so instead of telling the user to wait for work", () => {
  // The service gives every Draining state the NoWork reason.
  const noNewTasks: SimpleState = {
    ...working(),
    mode: "Draining",
    reason: { NoWork: { action: "Wait for work to become available" } },
  };
  assert.equal(whyLine(noNewTasks), "Taking no new tasks; the current one will finish.");
  assert.equal(
    whyLine({ ...noNewTasks, task: null }),
    "Taking no new tasks; the current one will finish.",
  );
  assert.equal(
    whyLine({ ...noNewTasks, reason: null }),
    "Taking no new tasks; the current one will finish.",
  );
  assert.equal(
    announcement(working(), noNewTasks),
    "Forager: Finishing the current task. example-org/example-repo #123. Taking no new tasks; the current one will finish.",
  );
  // Any other reason is still shown.
  assert.equal(
    whyLine({
      ...noNewTasks,
      reason: { LoginExpired: { which: "github", action: "Sign in to GitHub again from the app" } },
    }),
    "GitHub login expired. Sign in to GitHub again from the app.",
  );
  // Outside Draining, NoWork keeps its own sentence.
  assert.equal(
    whyLine({ ...noNewTasks, mode: "Idle", task: null }),
    "No work available from the hive. Wait for work to become available.",
  );
});

test("a relay without a role has no role row", () => {
  assert.equal(value(working(), "role"), undefined);
  assert.equal(fields(working()).length, 7);
});

test("a relay that asked for a role shows it on its row", () => {
  const state = working();
  state.relay = { isolation: "podman", role: "reviewer" };
  state.relay_role = "reviewer";
  assert.equal(value(state, "role"), "reviewer");
  assert.deepEqual(
    fields(state)
      .map((f) => f.key)
      .slice(0, 2),
    ["hive", "role"],
  );
});

test("a role chosen for the next start is shown as such", () => {
  const state = working();
  state.relay_role = "reviewer";
  assert.equal(value(state, "role"), "None (reviewer from the next start)");
  state.relay = { isolation: "podman", role: "scanner" };
  assert.equal(value(state, "role"), "scanner (reviewer from the next start)");
  state.relay_role = null;
  assert.equal(value(state, "role"), "scanner (none from the next start)");
  state.relay = null;
  state.relay_role = "scanner";
  assert.equal(value(state, "role"), "scanner (asked for at the next start)");
});

test("a hive without a relay is not contributing, and says how to start", () => {
  const joined = { hub_url: "https://hub.example", hive_name: "example-hive" };
  const state: SimpleState = {
    mode: "Idle",
    reason: null,
    hive: joined,
    relay: null,
    task: null,
    quota: null,
  };
  assert.equal(whyLine(state), "Not contributing. To contribute, choose Start contributing.");
});

test("on the page of the cards, the way to start again is a card's Start (#947)", () => {
  // After Stop all: the relay is stopped, and each card has its own Start.
  const stopped = {
    ...working(),
    mode: "Idle",
    task: null,
    reason: { NoWork: { action: "Wait for work to become available" } },
    relay: { ...working().relay!, status: "stopped" },
  } as SimpleState;
  assert.equal(
    whyLine(stopped, true),
    "Not contributing; the relay is stopped. To contribute again, choose Start on a relay's card.",
  );
  assert.match(announcement(null, stopped, true)!, /choose Start on a relay's card\.$/);
  // The page of a single relay has Start contributing, and keeps its words.
  assert.equal(
    whyLine(stopped),
    "Not contributing; the relay is stopped. To contribute again, choose Start contributing.",
  );
  assert.match(announcement(null, stopped)!, /choose Start contributing\.$/);
  // Review consent is on both pages.
  const noConsent = { ...stopped, setup: { consent: { Missing: { fix: "" } } } } as SimpleState;
  assert.match(whyLine(noConsent, true), /choose Review consent\.$/);
  // The hive's own relay has a card of its own there.
  const ownOnly = {
    mode: "Idle",
    reason: null,
    hive: working().hive,
    relay: null,
    task: null,
    quota: null,
    relays: [{ name: "docs" }],
  } as unknown as SimpleState;
  assert.equal(
    whyLine(ownOnly, true),
    "The hive's own relay is not running. To start it, choose Start on its card.",
  );
});

test("the usage reading names the AI tool as the list does, not as hivectl does", () => {
  const reading = (tool: string) =>
    withToolName({ ...working(), quota: { ...working().quota!, tool } });
  assert.equal(reading("claude").quota?.tool, "Claude Code");
  assert.equal(reading("agy").quota?.tool, "agy (Google Antigravity)");
  assert.equal(reading("codex").quota?.tool, "Codex (OpenAI)");
  // Without a reading there is nothing to name.
  assert.equal(withToolName({ ...working(), quota: null }).quota, null);
});

test("the command after a quit that failed is for the relays that still run", () => {
  const relay = (name: string, status = "working") => ({
    name,
    relay: { status, isolation: "podman" },
  });
  const says = (...relays: object[]) =>
    quitProblem("a relay did not stop", { ...working(), relays } as unknown as SimpleState).split(
      "your AI quota. ",
    )[1];
  const bees = relay("example-hive", "stopped");
  assert.equal(says(bees), '"hivectl relay stop example-hive" in a terminal stops it.');
  assert.equal(says(bees, relay("docs.2")), '"hivectl relay stop docs.2" in a terminal stops it.');
  assert.equal(
    says(bees, relay("docs"), relay("scan")),
    '"hivectl relay stop docs" and "hivectl relay stop scan" in a terminal stop them.',
  );
  assert.equal(
    says(relay("example-hive"), relay("docs"), relay("scan")),
    '"hivectl relay stop example-hive", "hivectl relay stop docs" and "hivectl relay stop scan" in a terminal stop them.',
  );
});

test("the quit dialog speaks of a window and its icon, or of the tab it is in", () => {
  const inTab = quitWhat();
  assert.match(inTab, /the program behind this tab/);
  assert.match(inTab, /only close this tab instead/);
  assert.ok(!inTab.includes("status icon"), inTab);
  assert.ok(!inTab.includes("this window"), inTab);
});
