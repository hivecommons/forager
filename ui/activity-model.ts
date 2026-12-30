// The finished tasks of the contributor, as the app reads them from the hive
// (`Activity` in crates/forager-core/src/hive/activity.rs), and the words for
// them. Kept free of the DOM for tests.

import { formatElapsed } from "./simple-view-model.ts";

export interface PullRequest {
  /// `owner/name` on github.com. The app has checked it.
  repository: string;
  number: number;
}

export interface FinishedTask {
  ended_at: string;
  repository: string | null;
  number: number | null;
  result: "finished" | "no_result" | "handed_back" | "failed" | "unknown";
  /// The task was to work on a pull request that was there already.
  rework: boolean;
  pushed: boolean | null;
  opened_pull_request: boolean;
  pull_requests: PullRequest[];
  /// Untrusted text: only ever shown as text.
  why: string | null;
  seconds: number | null;
  model: string | null;
  effort: string | null;
}

export type Activity =
  | { state: "tasks"; hive: string; tasks: FinishedTask[]; more: boolean }
  | { state: "signed_out" | "sign_in_unverified" | "http_not_accepted" | "no_answer"; hive: string }
  /// `no_service` is the page's own: the background service did not answer.
  | { state: "no_hive" | "no_service" };

/// What a task counts as. `other` ended without anything to show for it, or
/// in a way this version does not know, and is in none of the totals.
export type Kind = "done" | "back" | "failed" | "other";

export function kindOf(task: FinishedTask): Kind {
  switch (task.result) {
    case "finished":
      return "done";
    case "handed_back":
      return "back";
    case "failed":
      return "failed";
    default:
      return "other";
  }
}

/// Each kind's name, and its mark as the `d` of an SVG path in a 20 x 20 box:
/// a tick, an arrow back, a cross, a dash.
export const KIND: Record<Kind, { name: string; mark: string }> = {
  done: { name: "Finished", mark: "M4 10.5l4 4 8-9" },
  back: { name: "Handed back", mark: "M8 5L4 9l4 4M4 9h8a4 4 0 0 1 0 8h-2" },
  failed: { name: "Failed", mark: "M5 5l10 10M15 5L5 15" },
  other: { name: "No result", mark: "M5 10h10" },
};

/// A part of a sentence that is a link.
export interface Link {
  text: string;
  href: string;
}

/// The pull requests of `task` as links: "pull request #7", or "pull requests
/// #7, other/repository#8".
function links(task: FinishedTask): (string | Link)[] {
  const link = ({ repository, number }: PullRequest, before = ""): Link => ({
    text: `${before}${repository === task.repository ? "" : repository}#${number}`,
    href: `https://github.com/${repository}/pull/${number}`,
  });
  const [first, ...rest] = task.pull_requests;
  if (!first) return ["a pull request"];
  // An issue and the pull request for it can be in two repositories.
  if (rest.length === 0) return [link(first, "pull request ")];
  return ["pull requests ", link(first), ...rest.flatMap((next) => [", ", link(next)])];
}

/// How `task` ended, as text and links in reading order.
export function sentence(task: FinishedTask): (string | Link)[] {
  const why = task.why ? [`: ${task.why}`] : [];
  switch (task.result) {
    case "finished":
      // A repair that pushed nothing because no change was needed says that,
      // with the reason; one that pushed says so; one that may have either
      // says only that it was worked on.
      if (task.rework) {
        const start =
          task.pushed === false
            ? "No change was needed to "
            : task.pushed
              ? "Pushed a change to "
              : "Worked on ";
        return [start, ...links(task), ...(task.pushed === false ? why : [])];
      }
      if (task.opened_pull_request) return ["Finished, and opened ", ...links(task)];
      if (task.pushed) return ["Finished, and pushed a change"];
      return ["Finished without a pull request", ...why];
    case "no_result":
      return task.rework
        ? ["Ended without a change to ", ...links(task)]
        : ["Ended without a result"];
    case "handed_back":
      return ["Handed back to the hive", ...why];
    case "failed":
      return task.rework ? ["Failed on ", ...links(task), ...why] : ["Failed", ...why];
    default:
      return ["Ended in a way this version of Forager does not know"];
  }
}

/// The issue or pull request, such as "owner/name #7".
export function taskName({ repository, number }: FinishedTask): string {
  return [repository, number === null ? null : `#${number}`].filter(Boolean).join(" ") || "A task";
}

/// How long it took, the model and the effort: "23 min · claude-opus-5-5, high".
export function taskDetail({ seconds, model, effort }: FinishedTask): string {
  const time = seconds === null ? null : formatElapsed(seconds);
  return [time, [model, effort].filter(Boolean).join(", ")].filter(Boolean).join(" · ");
}

export interface Totals {
  finished: number;
  opened: number;
  back: number;
  failed: number;
}

export function totals(tasks: FinishedTask[]): Totals {
  const count = (kind: Kind) => tasks.filter((task) => kindOf(task) === kind).length;
  return {
    finished: count("done"),
    opened: tasks.filter((task) => task.opened_pull_request).length,
    back: count("back"),
    failed: count("failed"),
  };
}

/// The day `ended_at` is in, in local time: "Today", "Yesterday", or its date.
export function dayName(ended: Date, now: Date, month: "long" | "short"): string {
  if (Number.isNaN(ended.getTime())) return "Date unknown";
  const day = ended.toDateString();
  if (day === now.toDateString()) return "Today";
  const before = new Date(now.getFullYear(), now.getMonth(), now.getDate() - 1);
  if (day === before.toDateString()) return "Yesterday";
  // The page is in English, so its dates are too.
  const weekday = month === "long" ? "long" : undefined;
  return ended.toLocaleDateString("en", { weekday, month, day: "numeric" });
}

export interface Day {
  name: string;
  tasks: FinishedTask[];
}

/// `tasks` by the day they ended, in the order they are in.
export function byDay(tasks: FinishedTask[], now: Date): Day[] {
  const days = new Map<string, FinishedTask[]>();
  for (const task of tasks) {
    const name = dayName(new Date(task.ended_at), now, "long");
    days.set(name, [...(days.get(name) ?? []), task]);
  }
  return [...days].map(([name, tasks]) => ({ name, tasks }));
}

/// The time of day a task ended, as the desktop writes it, or "" when that is
/// not known.
export function clockTime(task: FinishedTask): string {
  const ended = new Date(task.ended_at);
  if (Number.isNaN(ended.getTime())) return "";
  return ended.toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" });
}

/// What stands where the list would be, when there is none.
export interface Message {
  title: string;
  hint?: string;
  retry?: boolean;
  link?: Link;
}

const SETUP: Link = { text: "Open setup checklist", href: "first-run.html" };

/// Why there is no list, or null when there are tasks to show. `what` is what
/// is missing ("recent work"), `hint` what to know when the hive is silent.
export function noList(
  activity: Activity,
  days: number,
  what: string,
  hint: string,
): Message | null {
  switch (activity.state) {
    case "tasks":
      if (activity.tasks.length > 0) return null;
      return {
        title: `No finished tasks in the last ${days === 1 ? "24 hours" : `${days} days`}.`,
        hint: "Each task appears here when it ends, also while this window is closed.",
      };
    case "no_hive":
      return {
        title: "No hive is chosen, so there is no work to show.",
        link: { text: "Choose a hive", href: "choose-hive.html" },
      };
    case "signed_out":
      return {
        title: "Forager is not signed in to GitHub, so it does not know whose work to show.",
        link: SETUP,
      };
    case "sign_in_unverified":
      return {
        title: "GitHub did not confirm your sign-in, so Forager does not know whose work to show.",
        retry: true,
        link: SETUP,
      };
    case "http_not_accepted":
      return {
        title: `The connection to this hive is not encrypted, so Forager has not sent it your GitHub name to ask for your ${what}.`,
        hint: "Accept the connection on the Hives page first.",
        link: { text: "Open Hives", href: "choose-hive.html" },
      };
    case "no_service":
      return {
        title: `Forager's background service did not answer, so your ${what} cannot be shown.`,
        retry: true,
      };
    default:
      return {
        title: `The hive did not answer, so your ${what} cannot be shown.`,
        hint,
        retry: true,
      };
  }
}
