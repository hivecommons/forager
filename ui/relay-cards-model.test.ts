import assert from "node:assert/strict";
import test from "node:test";
import { ownTool, ownToolNote, relayCards, summaryText } from "./relay-cards-model.ts";
import type { CardsState } from "./relay-cards-model.ts";

const relay = { status: "working", isolation: "podman", version: "6" };
const task = { repository: "org/app", issue_or_pr: "#5", elapsed_seconds: 600, progress: null };
const noWork = { NoWork: { action: "Wait for work to become available" } };

// The hive's own relay alone, before a start.
const before = {
  mode: "Idle",
  reason: null,
  hive: { hub_url: "https://hub.example", hive_name: "bluefin" },
  relay: null,
  task: null,
  quota: null,
  tool: "claude",
  relay_model: { model: "claude-opus-5-5", effort: "high" },
  setup: { consent: "Ok" },
  after_task: null,
  starting: null,
  relays: [],
  relay_roles: {},
} as unknown as CardsState;

const working = {
  ...before,
  mode: "Working",
  relay,
  task,
  relays: [
    { name: "bluefin", mode: "Working", relay, task, reason: null, quota: null },
    {
      name: "knuckle-claude-sonnet-5-6-high",
      mode: "Working",
      relay,
      task: { ...task, issue_or_pr: "#412", elapsed_seconds: 360 },
      reason: null,
      quota: null,
    },
  ],
} as unknown as CardsState;

const joined = (relays: string[] = [], more: object = {}) =>
  [
    {
      name: "bluefin",
      hub: "",
      active: true,
      disabled: false,
      relays,
      ...more,
    },
  ] as never;

test("before a start, the hive's own relay has a card with Start", () => {
  const [own] = relayCards(before, joined());
  assert.equal(own.name, "bluefin");
  assert.equal(own.own, true);
  assert.equal(own.state, "Not running");
  assert.deepEqual(own.actions, ["start"]);
  // The card says whose relay it is.
  assert.ok(!("sub" in own));
});

test("the hive's own card names the tool the relay will really run", () => {
  const [claude] = relayCards(before, joined());
  assert.equal(claude.tool, "claude");
  assert.equal(claude.savedForHive, false);
  assert.equal(claude.model, "claude-opus-5-5 · effort high");
  // A hive with a tool of its own runs that one, and the card says where it
  // comes from.
  const saved = { ...before, tool: "omp", hive_tool: "omp" } as CardsState;
  const [own] = relayCards(saved, joined());
  assert.equal(own.tool, "omp");
  assert.equal(own.savedForHive, true);
  assert.equal(ownTool(saved), "omp");
  assert.equal(ownTool(before), "claude");
  // A tool that chooses its model and effort itself has no Model line.
  const chooses = {
    ...saved,
    hive_tool: "bob",
    tool: "bob",
    relay_model: { model: "", effort: "" },
  } as CardsState;
  assert.equal(relayCards(chooses, joined())[0].model, null);
});

test("where hivectl has another tool saved, the own card says so before Start", () => {
  // The card, Start and Settings speak of the tool the service starts the
  // relay with; hivectl has another one saved, so that start is refused.
  const profile = joined([], { own_tools: ["copilot"] });
  const [own] = relayCards(before, profile);
  assert.equal(own.tool, "claude");
  assert.equal(own.savedForHive, false);
  assert.equal(
    own.note,
    "GitHub Copilot is saved for this hive in hivectl, so its own relay cannot run Claude Code. Choose GitHub Copilot on the Hives page, or add a relay for Claude Code.",
  );
  assert.equal(ownToolNote(profile[0], "claude"), own.note);
  // Where the saved one is the tool the relay runs, there is nothing to say.
  const agreed = joined([], { own_tools: ["claude"] });
  assert.equal(relayCards(before, agreed)[0].note, null);
  assert.equal(ownToolNote(agreed, "claude"), null);
  assert.equal(ownToolNote(undefined, "claude"), null);
});

test("a role is on the card, and none is said to be general work", () => {
  const [own] = relayCards({ ...before, relay_role: "scanner" } as CardsState, joined());
  assert.equal(own.role, "scanner");
  assert.equal(relayCards(before, joined())[0].role, null);
});

test("while it works, the hive's own relay has Pause and Stop", () => {
  const [own, added] = relayCards(working, joined());
  assert.equal(own.state, "Working");
  assert.equal(own.kind, "working");
  assert.deepEqual(own.actions, ["pause", "stop"]);
  assert.equal(own.task?.words, "org/app #5");
  assert.equal(own.task?.time, "Running for 10 min");
  // Open session is there as long as the relay runs: the page offers it
  // wherever the card has Stop.
  assert.ok(own.actions.includes("stop"));
  assert.equal(added.actions.includes("stop"), true);
});

test("a paused relay resumes, and one that finishes has no Pause", () => {
  const paused = {
    ...working,
    mode: "Paused",
    relays: working.relays!.map((row) =>
      row.name === "bluefin" ? { ...row, mode: "Paused" } : row,
    ),
  } as CardsState;
  assert.deepEqual(relayCards(paused, joined())[0].actions, ["resume", "stop"]);
  // A paused task does not go on: its time stands still between snapshots.
  assert.equal(relayCards(paused, joined(), 90)[0].task?.time, "Running for 10 min");
  const draining = {
    ...working,
    mode: "Draining",
    relays: working.relays!.map((row) =>
      row.name === "bluefin" ? { ...row, mode: "Draining" } : row,
    ),
  } as CardsState;
  const [own] = relayCards(draining, joined());
  assert.deepEqual(own.actions, ["pause", "stop"]);
  assert.ok(own.actions.includes("stop"));
});

test("an added relay that does not run has a card on both pages", () => {
  const saved = joined(["docs"]);
  const cards = relayCards(before, saved, 0, true);
  assert.equal(cards.length, 2);
  const [own, docs] = cards;
  assert.equal(own.own, true);
  assert.equal(docs.name, "docs");
  assert.equal(docs.state, "Not running");
  assert.equal(docs.why, "Not started by Forager");
  // Remove is only on Your relays, only for an added relay that does not
  // run.
  assert.deepEqual(docs.actions, ["start", "remove"]);
  const status = relayCards(before, saved, 0, false);
  assert.deepEqual(status[1].actions, ["start"]);
  // The hive's own relay has no Remove on either page.
  assert.ok(!status[0].actions.includes("remove"));
});

test("a relay Forager started and stopped is not 'Not started by Forager' (#947)", () => {
  // The service keeps the limits it started a relay with, also once it
  // stopped: that is the relay Forager started.
  const stopped = { ...before, started_limits: { docs: { memory_gb: 4 } } } as CardsState;
  const [, docs] = relayCards(stopped, joined(["docs"]));
  assert.equal(docs.state, "Not running");
  assert.equal(docs.why, null);
  assert.deepEqual(docs.actions, ["start"]);
  // Its name is compared without regard to case, as the service keeps it.
  const [, upper] = relayCards(stopped, joined(["Docs"]));
  assert.equal(upper.why, null);
  // One it never started still says so.
  const [, , scan] = relayCards(stopped, joined(["docs", "scan"]));
  assert.equal(scan.why, "Not started by Forager");
});

test("a relay whose name hivectl wrote in another case has one card", () => {
  const runs = {
    ...working,
    relays: [{ name: "Docs", mode: "Working", relay, task, reason: null, quota: null }],
  } as CardsState;
  const cards = relayCards(runs, joined(["docs"]));
  // It runs, so it is not also "not started by Forager".
  assert.deepEqual(
    cards.filter((card) => card.name.toLowerCase() === "docs").map((card) => card.name),
    ["Docs"],
  );
  assert.ok(cards.every((card) => card.why !== "Not started by Forager"));
});

test("a copy has a card of its own, behind its relay", () => {
  const withCopy = {
    ...working,
    relays: [
      ...working.relays!,
      {
        name: "docs.2",
        mode: "Working",
        relay,
        task: null,
        reason: null,
        quota: null,
      },
    ],
  } as CardsState;
  const cards = relayCards(withCopy, joined(["docs"]));
  const names = cards.map((card) => card.shown);
  assert.deepEqual(names, ["bluefin", "knuckle-claude-sonnet-5-6-high", "docs 2", "docs"]);
  // A running copy keeps Remove off its relay's card.
  const saved = joined(["docs"]);
  const all = relayCards(withCopy, saved);
  assert.deepEqual(all.find((card) => card.name === "docs.2")!.actions, ["pause", "stop"]);
  assert.deepEqual(all.find((card) => card.name === "docs")!.actions, ["start"]);
});

test("an added relay's card names its AI tool and model", () => {
  const saved = joined(["docs"], {
    relay_tools: { docs: "codex" },
    relay_models: { docs: { model: "gpt-6.2-sol", effort: "medium" } },
  });
  const [, docs] = relayCards(before, saved);
  assert.equal(docs.tool, "codex");
  assert.equal(docs.model, "gpt-6.2-sol · effort medium");
  assert.equal(docs.savedForHive, false);
  assert.equal(docs.role, null);
  // A role saved for it is on its card.
  const withRole = { ...before, relay_roles: { docs: "reviewer" } } as CardsState;
  assert.equal(relayCards(withRole, saved)[1].role, "reviewer");
});

test("a relay that ended by itself says why and can be dismissed", () => {
  const ended = {
    ...working,
    relays: [working.relays![0]],
    ended: [
      {
        name: "docs",
        mode: "Idle",
        relay: null,
        task: null,
        reason: { RelayStopped: { action: "" } },
        quota: null,
      },
    ],
  } as unknown as CardsState;
  const [, docs] = relayCards(ended, joined(["docs"]));
  assert.equal(docs.state, "Not running");
  assert.ok(docs.why?.includes("stopped by itself"));
  assert.equal(docs.dismiss, true);
  assert.deepEqual(docs.actions, ["start"]);
});

test("a relay that starts has a card that says so and waits", () => {
  const starting = {
    ...before,
    starting: { relay: "docs", downloading: false, since: 0 },
  } as CardsState;
  const [, docs] = relayCards(starting, joined(["docs"]));
  assert.equal(docs.state, "Starting…");
  assert.equal(docs.kind, "working");
  assert.equal(docs.wait, true);
  assert.deepEqual(docs.actions, ["start"]);
});

test("a relay that hivectl brings back says so on its card, with only Stop", () => {
  // The service reports such a relay as starting, with the mode Idle: the
  // hive's own, and an added one the same way.
  const coming = {
    ...working,
    mode: "Idle",
    task: null,
    relay: { status: "starting", isolation: "", version: "6" },
    relays: [
      {
        ...working.relays![0],
        mode: "Idle",
        task: null,
        relay: { status: "starting", isolation: "", version: "6" },
      },
      {
        ...working.relays![1],
        mode: "Idle",
        task: null,
        relay: { status: "starting", isolation: "", version: "6" },
      },
    ],
  } as unknown as CardsState;
  const [own, added] = relayCards(coming, joined());
  assert.equal(own.state, "Starting…");
  assert.equal(own.kind, "working");
  assert.deepEqual(own.actions, ["stop"]);
  assert.equal(added.state, "Starting…");
  assert.equal(added.kind, "working");
  assert.deepEqual(added.actions, ["stop"]);
  // Once it runs again, the card says what it does again.
  const back = { ...coming, relay, relays: working.relays } as unknown as CardsState;
  const [ownAgain, addedAgain] = relayCards(back, joined());
  assert.equal(ownAgain.state, "Idle");
  assert.deepEqual(ownAgain.actions, ["pause", "stop"]);
  assert.equal(addedAgain.state, "Working");
});

test("a relay that ended and needs attention says so on its card", () => {
  const ended = {
    ...working,
    relays: [working.relays![0]],
    ended: [
      {
        name: "docs",
        mode: "NeedsAttention",
        relay: null,
        task: null,
        reason: { RelayStopped: { action: "" } },
        quota: null,
      },
    ],
  } as unknown as CardsState;
  const [, docs] = relayCards(ended, joined(["docs"]));
  assert.equal(docs.state, "Needs attention");
  assert.equal(docs.kind, "attention");
  assert.equal(docs.dismiss, true);
});

test("a relay that starts cannot be removed on Your relays", () => {
  const starting = {
    ...before,
    starting: { relay: "docs", downloading: true, since: 0 },
  } as CardsState;
  const [, docs] = relayCards(starting, joined(["docs"]), 0, true);
  assert.deepEqual(docs.actions, ["start"]);
  assert.equal(docs.wait, true);
});

test("the hive's own card says why it does nothing, as an added relay's does", () => {
  // It runs and waits for the quota to reset: an added relay's card says so,
  // and so does the hive's own.
  const reserve = { QuotaReserveReached: { action: "" } };
  const waiting = {
    ...working,
    mode: "Idle",
    task: null,
    reason: reserve,
    relays: [{ name: "bluefin", mode: "Idle", relay, task: null, reason: reserve, quota: null }],
  } as unknown as CardsState;
  const [own] = relayCards(waiting, joined());
  assert.equal(own.state, "Idle");
  assert.equal(own.why, "Quota reserve reached; waiting for reset.");
  // It ended by itself: the card says why it needs attention, also once its
  // container is gone.
  const ended = {
    ...waiting,
    mode: "NeedsAttention",
    reason: { ModelUsageUnreadable: { action: "" } },
    relay: { ...relay, status: "stopped" },
    relays: [],
  } as unknown as CardsState;
  const [stopped] = relayCards(ended, joined());
  assert.equal(stopped.state, "Needs attention");
  assert.equal(stopped.kind, "attention");
  assert.equal(
    stopped.why,
    "Forager cannot read how much of this model's usage is left, so the relay takes no tasks.",
  );
  // A stop the person asked for is only not running: no reason, no fault.
  const quit = {
    ...ended,
    mode: "Idle",
    reason: noWork,
  } as unknown as CardsState;
  const [after] = relayCards(quit, joined());
  assert.equal(after.state, "Not running");
  assert.equal(after.why, null);
  assert.equal(after.kind, "idle");
});

test("while the hive's own relay starts, its card offers only what works then", () => {
  const starting = {
    ...before,
    starting: { relay: "bluefin", downloading: false, since: 0 },
  } as CardsState;
  const [own] = relayCards(starting, joined());
  assert.equal(own.state, "Starting…");
  // Pause and Stop are for a relay that runs; Start only waits meanwhile, as
  // an added relay's card does while it starts.
  assert.deepEqual(own.actions, ["start"]);
  assert.equal(own.wait, true);
  assert.equal(own.why, null);
});

test("a relay whose key was refused leads to the boxes of its tool", () => {
  const refused = {
    ...working,
    relays: [
      working.relays![0],
      {
        name: "docs",
        mode: "NeedsAttention",
        relay,
        task: null,
        reason: { ToolKeyRefused: { action: "Enter a working one in Preferences" } },
        quota: null,
      },
    ],
  } as unknown as CardsState;
  const [own, docs] = relayCards(refused, joined(["docs"], { relay_tools: { docs: "bob" } }));
  assert.deepEqual(docs.step, { href: "preferences.html#bob", words: "Open Preferences" });
  assert.equal(own.step, null);
  // The hive's own relay leads there too: a page whose banner already offers
  // it leaves the step off the card, but the card has it.
  const refusedOwn = {
    ToolKeyRefused: { action: "Enter a working one in Preferences" },
  };
  const ownRefused = {
    ...working,
    mode: "NeedsAttention",
    reason: refusedOwn,
    relays: [
      {
        name: "bluefin",
        mode: "NeedsAttention",
        relay,
        task: null,
        reason: refusedOwn,
        quota: null,
      },
    ],
  } as unknown as CardsState;
  const [ownCard] = relayCards(ownRefused, joined());
  assert.deepEqual(ownCard.step, { href: "preferences.html#claude", words: "Open Preferences" });
  // Not while its start is under way.
  const starting = { ...ownRefused, starting: { relay: "bluefin", downloading: false, since: 0 } };
  assert.equal(relayCards(starting, joined())[0].step, null);
});

test("the summary card counts the relays that work", () => {
  const said = summaryText(relayCards(working, joined()), "bluefin");
  assert.equal(said.count, "2 of 2 relays are working");
  assert.equal(said.working, "They work for bluefin.");
  const one = {
    ...working,
    relays: [
      working.relays![0],
      { ...working.relays![1], mode: "Idle", task: null, reason: noWork },
    ],
  } as CardsState;
  const saidOne = summaryText(relayCards(one, joined()), "bluefin");
  assert.equal(saidOne.count, "1 of 2 relays is working");
  assert.equal(saidOne.working, "bluefin is working for bluefin.");
  assert.equal(saidOne.running, true);
  // Both run and wait for a task: the card counts them and Stop all stays.
  const waiting = {
    ...working,
    mode: "Idle",
    task: null,
    relays: working.relays!.map((row) => ({ ...row, mode: "Idle", task: null, reason: noWork })),
  } as CardsState;
  const saidWaiting = summaryText(relayCards(waiting, joined()), "bluefin");
  assert.equal(saidWaiting.count, "0 of 2 relays are working");
  assert.equal(saidWaiting.working, "None of them works for bluefin.");
  assert.equal(saidWaiting.running, true);
  const paused = {
    ...working,
    relays: [working.relays![0], { ...working.relays![1], mode: "Paused" }],
  } as CardsState;
  assert.equal(summaryText(relayCards(paused, joined()), "bluefin").running, true);
});

test("while no relay runs, the summary card says how to start one and has no Stop all", () => {
  const none = summaryText(
    relayCards(before, joined(["knuckle-claude-sonnet-5-6-high"])),
    "bluefin",
  );
  assert.equal(none.count, "No relay is running");
  assert.equal(none.working, "Start a relay below to work for bluefin.");
  assert.equal(none.active, true);
  assert.equal(none.running, false);
  // A relay whose start is under way runs for the card at the top.
  const starting = {
    ...before,
    starting: { relay: "knuckle-claude-sonnet-5-6-high", downloading: false, since: 0 },
  } as unknown as CardsState;
  const said = summaryText(
    relayCards(starting, joined(["knuckle-claude-sonnet-5-6-high"])),
    "bluefin",
  );
  assert.equal(said.running, true);
  assert.equal(said.count, "1 of 2 relays is working");
});

test("a relay that waits for a sign-in to agy says so on its card", () => {
  const waiting = {
    ...working,
    relays: [
      working.relays![0],
      {
        name: "docs",
        mode: "NeedsAttention",
        relay,
        task: null,
        reason: { AgyNotSignedIn: { action: "" } },
        quota: null,
      },
    ],
  } as CardsState;
  const [, docs] = relayCards(waiting, joined(["docs"]));
  assert.equal(docs.signIn, true);
  assert.equal(docs.kind, "attention");
});
