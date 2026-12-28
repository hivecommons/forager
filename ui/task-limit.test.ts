import assert from "node:assert/strict";
import { test } from "node:test";
import * as choice from "./hive-choice.ts";
import * as view from "./simple-view-model.ts";

// What the service sends for Pi, which does not say how much is left.
const pi = (task_limit: number, tasks: object | null = null) =>
  JSON.parse(
    `{ "mode": "Idle", "reason": null, "task": null, "quota": null, "tool": "pi",
       "quota_reserve_percent": 20, "task_limit": ${task_limit},
       "relay": ${tasks === null ? "null" : `{ "isolation": "podman", "status": "ready", "tasks": ${JSON.stringify(tasks)} }`} }`,
  );
const claude = JSON.parse('{ "tool": "claude", "quota_reserve_percent": 20 }');

test("a tool that says how much is left keeps a share, another stops after tasks", () => {
  const share = choice.keepChoice(claude);
  assert.equal(share?.label, "Keep for myself");
  assert.equal(share?.text(share.saved), "20%");
  assert.deepEqual(share?.save(30), ["update_settings", { quotaReservePercent: 30 }]);

  const tasks = choice.keepChoice(pi(3));
  assert.equal(tasks?.label, "Stop after");
  assert.equal(tasks?.saved, 3);
  assert.deepEqual(
    tasks?.values.map((value) => tasks.text(value)),
    ["1 new task", "3 new tasks", "5 new tasks", "10 new tasks", "20 new tasks", "No limit"],
  );
  assert.deepEqual(tasks?.save(0), ["set_task_limit", { tool: "pi", limit: 0 }]);
  assert.match(tasks?.hint ?? "", /^Pi does not say how much is left/);
  assert.equal(choice.keepChoice(null), null);
});

test("an OpenRouter key's own limit is said next to the task count", () => {
  const hint = (tool: string, openrouter_credit?: { cents_left: number | null }) =>
    choice.keepChoice({ tool, task_limit: 3, openrouter_credit })?.hint ?? "";
  assert.match(hint("openrouter", { cents_left: 420 }), /^\$4\.20 was left of this OpenRouter key/);
  assert.match(hint("openrouter", { cents_left: 0 }), /^\$0\.00 was left/);
  assert.match(hint("openrouter", { cents_left: null }), /has no spending limit. Set one/);
  assert.match(hint("openrouter"), /^OpenRouter does not say how much is left/);
  // Kept in the state while another tool is chosen.
  assert.match(hint("pi", { cents_left: 420 }), /^Pi does not say how much is left/);
});

test("a limit from the settings file is offered too, and no limit stays last", () => {
  assert.deepEqual(choice.keepChoice(pi(7))?.values, [1, 3, 5, 7, 10, 20, 0]);
});

test("a saved limit says which start uses it", () => {
  const tasks = choice.keepChoice(pi(3));
  assert.equal(tasks?.savedText(5, false), "Saved. The next start stops after 5 new tasks.");
  assert.equal(
    tasks?.savedText(0, true),
    "Saved. The running relay keeps the limit it has. The next start has no limit.",
  );
});

test("the Status page counts the tasks in place of a usage reading", () => {
  const quota = (state: ReturnType<typeof pi>) =>
    view.fields(state).find((field) => field.key === "quota")?.value;
  assert.equal(quota(pi(3)), "Stops after 3 new tasks");
  assert.equal(quota(pi(0)), "No limit on new tasks");
  // A running relay has the limit it was started with, not the saved one.
  assert.equal(quota(pi(3, { taken: 1, limit: 5, done: false })), "Took 1 of 5 new tasks");
  // hive counts a task late: 1 while the second one runs.
  const working = {
    ...pi(3, { taken: 1, limit: 5, done: false }),
    mode: "Working",
    task: { issue_or_pr: "7", repository: "example/repo" },
  };
  assert.equal(quota(working), "Stops after 5 new tasks");
});

test("the Your relays page says that such a tool stops after a number of tasks", () => {
  assert.equal(choice.tasksHint("claude"), null);
  assert.match(choice.tasksHint("pi") ?? "", /^Pi does not say how much is left, .* new tasks: 3,/);
});
