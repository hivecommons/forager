// "Recent work" on the Status page: the last day in one line, and the last
// three finished tasks. It asks by itself, so a hive that is slow or down
// holds up nothing else on the page.

import { fill, finishedTasks, messageCard, workList } from "./activity-list.ts";
import { noList } from "./activity-model.ts";
import type { Activity } from "./activity-model.ts";
import { onNewDay } from "./new-day.ts";
import { dayAndTime, lastDay } from "./recent-work-model.ts";
import type { SimpleState } from "./simple-view-model.ts";

/// How far back it asks, in days, so that there is something to show after a
/// quiet day.
const DAYS = 7;

/// How long after a task has ended it asks again. The hive writes a task down
/// only once it has looked for its pull request on GitHub.
const AFTER_A_TASK = 10_000;

/// The tasks the relays in `state` work on.
function running(state: SimpleState): string[] {
  const tasks = [state.task, ...(state.relays ?? []).map((relay) => relay.task)];
  return tasks.flatMap((task) => (task ? [`${task.repository} ${task.issue_or_pr}`] : []));
}

/// Fill `box`, and `said` for a screen reader after "Try again". The keyboard
/// goes to `heading` when what it was on goes away. Give each state of the
/// service to what this returns, and null when it is gone: the tasks are asked
/// for again when one ends, when the hive changes, and once when the service is
/// back.
export function recentWork(
  box: HTMLElement,
  heading: HTMLElement,
  said: HTMLElement,
): (state: SimpleState | null) => void {
  let shown: Activity["state"] | null = null;
  let before: SimpleState | null = null;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let asked = false;
  // Once for each connection: a state comes every few seconds.
  let mayAsk = true;
  // The list as it last arrived, shown again with the day it now is.
  let arrived: Activity | null = null;

  const load = (): void => {
    shown = null;
    arrived = null;
    fill(box, heading, messageCard({ title: "Loading your recent work…" }, load));
    void ask();
  };
  const again = (): void => {
    asked = true;
    load();
  };
  const show = (activity: Activity): void => {
    const now = new Date();
    shown = activity.state;
    const none = noList(activity, DAYS, "recent work", "Work in progress is not affected.");
    const tasks = activity.state === "tasks" ? activity.tasks : [];
    const summary = document.createElement("p");
    summary.className = "hint work-summary";
    summary.textContent = lastDay(tasks, now);
    if (none) fill(box, heading, messageCard(none, again));
    else {
      const last = workList(tasks.slice(0, 3), (task) => dayAndTime(task, now));
      fill(box, heading, summary, last);
    }
    if (asked) said.textContent = none?.title ?? summary.textContent;
    asked = false;
  };
  const ask = finishedTasks(
    () => DAYS,
    (activity) => {
      arrived = activity;
      show(activity);
    },
  );
  // The words that name a day are right whenever the contributor looks, also
  // in a tab that stayed open over midnight, without a new ask.
  onNewDay(() => {
    if (arrived !== null) show(arrived);
  });
  load();

  return (state) => {
    if (state === null) {
      mayAsk = true;
      return;
    }
    const last = before;
    before = state;
    const otherHive = last !== null && last.hive?.hive_name !== state.hive?.hive_name;
    if (otherHive || (shown === "no_service" && mayAsk)) {
      mayAsk = false;
      load();
    }
    const now = running(state);
    if (last === null || running(last).every((task) => now.includes(task))) return;
    clearTimeout(timer);
    timer = setTimeout(() => void ask(), AFTER_A_TASK);
  };
}
