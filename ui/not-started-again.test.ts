import assert from "node:assert/strict";
import test from "node:test";
import { notStartedText } from "./not-started-again.ts";
import { reasonText } from "./relay-status.ts";
import { allRows } from "./several-relays.ts";
import type { AllState } from "./several-relays.ts";

const relay = { status: "working", isolation: "podman", version: "6" };
const row = (name: string) => ({
  name,
  mode: "Working",
  relay,
  task: null,
  reason: null,
  quota: null,
});
const state = (runs: string[], missing?: string[]) =>
  ({
    ...row("bees"),
    relay: runs.includes("bees") ? relay : null,
    hive: { hub_url: "https://hub.example", hive_name: "bees" },
    relays: runs.map(row),
    not_started_again: missing,
  }) as unknown as AllState;

test("the card names the relays that have not started again and what goes on", () => {
  assert.equal(notStartedText(null), null);
  assert.equal(notStartedText(state(["bees"])), null);
  assert.deepEqual(notStartedText(state(["bees"], ["docs", "scan"])), {
    title: "2 relays have not started again",
    detail: "docs and scan ran until the restart. bees keeps going either way.",
  });
  assert.deepEqual(notStartedText(state(["bees", "docs"], ["scan"])), {
    title: "scan has not started again",
    detail: "It ran until the restart. The other relays keep going either way.",
  });
  assert.deepEqual(notStartedText(state(["bees"], ["docs", "docs.2", "scan"])), {
    title: "3 relays have not started again",
    detail: "docs, docs 2 and scan ran until the restart. bees keeps going either way.",
  });
  // The one that ran beside them has ended.
  assert.deepEqual(notStartedText(state([], ["scan"])), {
    title: "scan has not started again",
    detail: "It ran until the restart.",
  });
});

test("the heading after a restart says whether it is about one relay or several", () => {
  const action = "Start again on the Status page starts bees and docs";
  assert.equal(
    reasonText({ LendingPausedAfterRestart: { action, several: true } }),
    `Your relays have not started again. ${action}.`,
  );
  assert.equal(
    reasonText({ LendingPausedAfterRestart: { action: "Choose Start again on the Status page" } }),
    "Your relay has not started again. Choose Start again on the Status page.",
  );
});

test("the row of the hive's own relay leaves it to the card", () => {
  const paused = {
    ...state(["docs"], ["bees", "scan"]),
    mode: "NeedsAttention",
    reason: { LendingPausedAfterRestart: { action: "", several: true } },
  } as unknown as AllState;
  const [own] = allRows(paused);
  assert.deepEqual([own!.name, own!.label, own!.start], ["bees", "Not running", "Start"]);
  // An older service has no card.
  const [before] = allRows({ ...paused, not_started_again: undefined });
  assert.deepEqual([before!.label, before!.start], ["Needs attention", "Start again"]);
});
