import assert from "node:assert/strict";
import { test } from "node:test";
import { clockTime } from "./activity-model.ts";
import type { FinishedTask } from "./activity-model.ts";
import { dayAndTime, lastDay } from "./recent-work-model.ts";

const task = (more: Partial<FinishedTask> = {}): FinishedTask => ({
  ended_at: "",
  repository: "example-org/app",
  number: 7,
  result: "finished",
  rework: false,
  pushed: null,
  opened_pull_request: false,
  pull_requests: [],
  why: null,
  seconds: null,
  model: null,
  effort: null,
  ...more,
});
const opened = (ended_at: string) => task({ ended_at, opened_pull_request: true });

/// A time on this computer's clock, as the hive writes it.
const at = (day: number, hour: number, minute = 0) =>
  new Date(2026, 11, day, hour, minute).toISOString();
const NOW = new Date(2026, 11, 24, 15, 0);

test("a time on the Status page has its day, unless that is today", () => {
  const today = task({ ended_at: at(24, 9, 30) });
  assert.equal(dayAndTime(today, NOW), clockTime(today));
  const yesterday = task({ ended_at: at(23, 9, 30) });
  assert.equal(dayAndTime(yesterday, NOW), `Yesterday, ${clockTime(yesterday)}`);
  const before = task({ ended_at: at(21, 9, 30) });
  assert.equal(dayAndTime(before, NOW), `Dec 21, ${clockTime(before)}`);
  assert.equal(dayAndTime(task({ ended_at: "" }), NOW), "Date unknown");
});

test("the line for the last day counts only that day", () => {
  const recent = opened(at(23, 15, 1));
  const older = opened(at(23, 14, 59));
  assert.equal(
    lastDay([recent, older], NOW),
    "In the last 24 hours: 1 finished, 1 pull request opened, 0 handed back, 0 failed.",
  );
  assert.equal(
    lastDay([recent, recent, { ...recent, result: "failed", opened_pull_request: false }], NOW),
    "In the last 24 hours: 2 finished, 2 pull requests opened, 0 handed back, 1 failed.",
  );
  assert.equal(lastDay([older], NOW), "No task ended in the last 24 hours.");
});

test("a repair that needed no change counts as finished", () => {
  const repair = task({
    ended_at: at(24, 9, 30),
    rework: true,
    pushed: false,
    pull_requests: [{ repository: "example-org/app", number: 7 }],
    why: "the pull request was green and mergeable",
  });
  assert.equal(
    lastDay([repair], NOW),
    "In the last 24 hours: 1 finished, 0 pull requests opened, 0 handed back, 0 failed.",
  );
});
