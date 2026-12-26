// The words of "Recent work" on the Status page. Kept free of the DOM for tests.

import { clockTime, dayName, totals } from "./activity-model.ts";
import type { FinishedTask } from "./activity-model.ts";

/// The line over the last tasks on the Status page.
export function lastDay(tasks: FinishedTask[], now: Date): string {
  const since = now.getTime() - 24 * 60 * 60 * 1000;
  const recent = tasks.filter((task) => Date.parse(task.ended_at) >= since);
  if (recent.length === 0) return "No task ended in the last 24 hours.";
  const { finished, opened, back, failed } = totals(recent);
  const requests = opened === 1 ? "pull request" : "pull requests";
  return `In the last 24 hours: ${finished} finished, ${opened} ${requests} opened, ${back} handed back, ${failed} failed.`;
}

/// The time of day a task ended, with its day before it unless that is today.
export function dayAndTime(task: FinishedTask, now: Date): string {
  const day = dayName(new Date(task.ended_at), now, "short");
  return day === "Today" ? clockTime(task) : [day, clockTime(task)].filter(Boolean).join(", ");
}
