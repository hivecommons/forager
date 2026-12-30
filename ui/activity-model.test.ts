import assert from "node:assert/strict";
import { test } from "node:test";
import {
  byDay,
  clockTime,
  kindOf,
  noList,
  sentence,
  taskDetail,
  taskName,
  totals,
} from "./activity-model.ts";
import type { Activity, FinishedTask } from "./activity-model.ts";

const task = (more: Partial<FinishedTask> = {}): FinishedTask => ({
  ended_at: "2026-12-24T14:05:00Z",
  repository: "example-org/app",
  number: 7,
  result: "finished",
  rework: false,
  pushed: null,
  opened_pull_request: false,
  pull_requests: [],
  why: null,
  seconds: 1381,
  model: "claude-opus-5-5",
  effort: "high",
  ...more,
});
const pull = (number: number, repository = "example-org/app") => ({ repository, number });
const opened = (number: number) =>
  task({ opened_pull_request: true, pull_requests: [pull(number)] });

/// A time on this computer's clock, as the hive writes it.
const at = (day: number, hour: number, minute = 0) =>
  new Date(2026, 11, day, hour, minute).toISOString();
const NOW = new Date(2026, 11, 24, 15, 0);

/// The sentence as it reads on the page.
const words = (of: FinishedTask) =>
  sentence(of)
    .map((part) => (typeof part === "string" ? part : part.text))
    .join("");

test("each task says how it ended", () => {
  const rework = { rework: true, pull_requests: [pull(7)] };
  const cases: [Partial<FinishedTask>, string][] = [
    [opened(9), "Finished, and opened pull request #9"],
    [
      { opened_pull_request: true, pull_requests: [pull(9, "other/app")] },
      "Finished, and opened pull request other/app#9",
    ],
    // The hive saw the pull request, and its address was not usable.
    [{ opened_pull_request: true }, "Finished, and opened a pull request"],
    [{}, "Finished without a pull request"],
    [{ why: "already fixed" }, "Finished without a pull request: already fixed"],
    [{ pushed: true }, "Finished, and pushed a change"],
    [{ ...rework, pushed: true }, "Pushed a change to pull request #7"],
    [rework, "Worked on pull request #7"],
    [
      { ...rework, pushed: true, pull_requests: [pull(7), pull(8, "other/app")] },
      "Pushed a change to pull requests #7, other/app#8",
    ],
    // A repair that needed no change says so, with the reason the relay gave.
    [
      {
        ...rework,
        pushed: false,
        why: "the pull request was green and mergeable",
      },
      "No change was needed to pull request #7: the pull request was green and mergeable",
    ],
    [
      { ...rework, pushed: false, why: "already fixed" },
      "No change was needed to pull request #7: already fixed",
    ],
    [{ result: "no_result" }, "Ended without a result"],
    [
      { ...rework, result: "no_result", pushed: false },
      "Ended without a change to pull request #7",
    ],
    [{ result: "handed_back" }, "Handed back to the hive"],
    [
      { result: "handed_back", why: "the relay lost its connection" },
      "Handed back to the hive: the relay lost its connection",
    ],
    [{ result: "failed" }, "Failed"],
    [{ result: "failed", why: "exit 1" }, "Failed: exit 1"],
    [
      { ...rework, result: "failed", why: "GitHub refused the push" },
      "Failed on pull request #7: GitHub refused the push",
    ],
    [{ result: "unknown" }, "Ended in a way this version of Forager does not know"],
    [
      { result: "invented-later" as FinishedTask["result"] },
      "Ended in a way this version of Forager does not know",
    ],
  ];
  for (const [more, expected] of cases) assert.equal(words(task(more)), expected);
});

test("a pull request is a link to GitHub", () => {
  assert.deepEqual(sentence(opened(9)), [
    "Finished, and opened ",
    { text: "pull request #9", href: "https://github.com/example-org/app/pull/9" },
  ]);
});

test("the name and the detail leave out what is not known", () => {
  assert.equal(taskName(task()), "example-org/app #7");
  assert.equal(taskName(task({ number: null })), "example-org/app");
  assert.equal(taskName(task({ repository: null, number: null })), "A task");
  assert.equal(taskDetail(task()), "23 min · claude-opus-5-5, high");
  assert.equal(taskDetail(task({ effort: null })), "23 min · claude-opus-5-5");
  assert.equal(taskDetail(task({ seconds: null })), "claude-opus-5-5, high");
  assert.equal(taskDetail(task({ seconds: null, model: null, effort: null })), "");
});

test("the totals count each task once, and one without a result not at all", () => {
  const tasks = [
    opened(9),
    task(),
    task({ rework: true, pushed: true, pull_requests: [pull(7)] }),
    // A repair that needed no change counts as finished.
    task({ rework: true, pushed: false, pull_requests: [pull(7)], why: "already fixed" }),
    task({ result: "handed_back" }),
    task({ result: "failed" }),
    task({ result: "no_result" }),
    task({ result: "unknown" }),
  ];
  const kinds = tasks.map(kindOf);
  assert.deepEqual(kinds, ["done", "done", "done", "done", "back", "failed", "other", "other"]);
  assert.deepEqual(totals(tasks), { finished: 4, opened: 1, back: 1, failed: 1 });
});

test("the days are those of this computer's clock, in the order of the tasks", () => {
  const tasks = [
    task({ ended_at: at(24, 0, 1), number: 1 }),
    task({ ended_at: at(23, 23, 59), number: 2 }),
    task({ ended_at: at(23, 8), number: 3 }),
    task({ ended_at: at(21, 8), number: 4 }),
    task({ ended_at: "soon", number: 5 }),
  ];
  assert.deepEqual(
    byDay(tasks, NOW).map(({ name, tasks }) => [name, tasks.map(({ number }) => number)]),
    [
      ["Today", [1]],
      ["Yesterday", [2, 3]],
      ["Monday, December 21", [4]],
      ["Date unknown", [5]],
    ],
  );
  assert.deepEqual(byDay([], NOW), []);
});

test("a time that cannot be read is left out", () => {
  assert.match(clockTime(task({ ended_at: at(24, 9, 30) })), /9.30/);
  assert.equal(clockTime(task({ ended_at: "" })), "");
});

test("each reason for having no list has its own words and way on", () => {
  const tasks = (list: FinishedTask[]): Activity => ({
    state: "tasks",
    hive: "bees",
    tasks: list,
    more: false,
  });
  const why = (activity: Activity, days = 7) => noList(activity, days, "work", "A hint.");
  assert.equal(why(tasks([task()])), null);
  assert.equal(why(tasks([]))?.title, "No finished tasks in the last 7 days.");
  assert.equal(why(tasks([]), 1)?.title, "No finished tasks in the last 24 hours.");

  const silent = why({ state: "no_answer", hive: "bees" });
  assert.deepEqual(silent, {
    title: "The hive did not answer, so your work cannot be shown.",
    hint: "A hint.",
    retry: true,
  });
  const out = why({ state: "signed_out", hive: "bees" });
  assert.match(out?.title ?? "", /not signed in to GitHub/);
  assert.equal(out?.link?.href, "first-run.html");
  const unverified = why({ state: "sign_in_unverified", hive: "bees" });
  assert.match(unverified?.title ?? "", /did not confirm your sign-in/);
  assert.equal(unverified?.retry, true);
  const none = why({ state: "no_hive" });
  assert.match(none?.title ?? "", /No hive is chosen/);
  assert.equal(none?.link?.href, "choose-hive.html");
  const service = why({ state: "no_service" });
  assert.match(service?.title ?? "", /background service did not answer/);
  assert.equal(service?.retry, true);
});
