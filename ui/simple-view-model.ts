// What the Simple View shows for a state snapshot. Kept free of the DOM for
// tests.

import { toolInfo, toolOf } from "./ai-tool.ts";
import { afterTaskText, besideWords, capital, newTasks, noNewTasksText } from "./relay-status.ts";
import { knownNames, shownName } from "./relay-copies.ts";
import { reasonText, relayStarting, relayStopped, stoppedText, works } from "./relay-status.ts";
import type { BesideView, QuotaView, RelayState, RelaysState, SlowStart } from "./relay-status.ts";

export type Mode = RelayState["mode"];

/// The states shown by the Simple View badge.
export type StatusKind = "working" | "paused" | "idle" | "attention" | "disconnected";

export interface TaskView {
  repository: string;
  issue_or_pr: string;
  elapsed_seconds: number;
  progress: string | null;
}

/// The part of the service's state the Simple View reads.
export interface SimpleState extends RelaysState {
  task: TaskView | null;
  quota: QuotaView | null;
  /// Consent is given once, for every hive and AI tool.
  setup?: { consent: "Ok" | { Missing: { fix: string } } };
  /// The relay shown is a copy that goes because fewer were chosen. The page
  /// finds this out itself.
  taken_away?: boolean;
}

export interface Field {
  /// Stable key, used as the element's data attribute.
  key: "hive" | "role" | "repository" | "task" | "elapsed" | "tool" | "isolation" | "quota";
  label: string;
  value: string;
}

const MODE_LABEL: Record<Mode, string> = {
  Working: "Working",
  Draining: "Finishing the current task",
  Paused: "Paused",
  Idle: "Idle",
  NeedsAttention: "Needs attention",
};

/// The drawing for each kind, as the `d` of an SVG path: `banner` in a 20 x 20
/// box beside the words, `sidebar` in a 12 x 12 box at the foot of the
/// sidebar. Shape as well as colour tells the kinds apart.
export const KIND_ICON: Record<StatusKind, { banner: string; sidebar: string }> = {
  // a play triangle; a dot
  working: { banner: "M7 5l7 5-7 5z", sidebar: "M6 1.5a4.5 4.5 0 1 0 0 9a4.5 4.5 0 1 0 0-9z" },
  // two bars
  paused: { banner: "M7.5 5.5v9M12.5 5.5v9", sidebar: "M4 2.5v7M8 2.5v7" },
  // a clock; a ring
  idle: {
    banner: "M10 3a7 7 0 1 0 0 14a7 7 0 1 0 0-14zM10 6v4l2.5 2",
    sidebar: "M6 1.5a4.5 4.5 0 1 0 0 9a4.5 4.5 0 1 0 0-9z",
  },
  // an exclamation mark
  attention: { banner: "M10 4.5v7M10 15v.1", sidebar: "M6 2v4.5M6 10v.1" },
  // a cross
  disconnected: { banner: "M6 6l8 8M14 6l-8 8", sidebar: "M2.5 2.5l7 7M9.5 2.5l-7 7" },
};

/// The kind a service mode shows as, given whether a task is running.
/// Draining with nothing to finish (it is entered from idle and paused
/// too) shows the idle ring; see forager-core's `StatusKind::of`, which
/// this matches.
export function statusKind(mode: Mode, taskRunning: boolean): StatusKind {
  switch (mode) {
    case "Working":
      return "working";
    case "Draining":
      return taskRunning ? "working" : "idle";
    case "Paused":
      return "paused";
    case "Idle":
      return "idle";
    case "NeedsAttention":
      return "attention";
  }
}

export function modeLabel(mode: Mode): string {
  return MODE_LABEL[mode];
}

/// The part of a state that tells whether the hive's own relay is still being
/// started, after longer than usual.
interface MaybeStarting {
  hive?: { hive_name: string } | null;
  starting?: SlowStart | null;
  task?: object | null;
  relay?: { beside?: BesideView[]; status?: unknown } | null;
  relays?: { name: string; mode: Mode; task: object | null; relay?: MaybeStarting["relay"] }[];
  ended?: { name: string; mode: Mode; task: object | null }[];
}

/// What each relay is doing, the hive's own first, when a named one runs or has
/// ended by itself.
/// Empty when there is only the hive's own.
function severalKinds(state: MaybeStarting & { mode: Mode }, taskRunning: boolean): StatusKind[] {
  const named = [...(state.relays ?? []), ...(state.ended ?? [])].filter(
    (row) => row.name !== state.hive?.hive_name,
  );
  if (named.length === 0) return [];
  const starts = state.starting?.relay;
  // One that starts is in neither list yet, unless it ended before.
  const first = starts && !ownRelayStarts(state) && !named.some((row) => row.name === starts);
  return [
    ownRelayStarts(state) || relayStarting(state) ? "working" : statusKind(state.mode, taskRunning),
    ...named.map((row) =>
      row.name === starts || relayStarting(row) ? "working" : statusKind(row.mode, works(row)),
    ),
    ...(first ? (["working"] as const) : []),
  ];
}

export function ownRelayStarts({ hive, starting }: MaybeStarting): boolean {
  return Boolean(starting) && starting?.relay === hive?.hive_name;
}

const startLabel = (starting: SlowStart): string =>
  starting.downloading ? "Downloading…" : "Starting…";

/// The words in the banner of one relay: the mode's, or that it is the hive's
/// own relay and is still being started, or that `hivectl` is bringing it
/// back.
export function bannerLabel(state: MaybeStarting & { mode: Mode }): string {
  if (ownRelayStarts(state)) return startLabel(state.starting!);
  return relayStarting(state) ? "Starting…" : modeLabel(state.mode);
}

/// The kind those words go with.
export function bannerKind(
  state: MaybeStarting & { mode: Mode },
  taskRunning: boolean,
): StatusKind {
  return ownRelayStarts(state) || relayStarting(state)
    ? "working"
    : statusKind(state.mode, taskRunning);
}

/// The name at the foot of the sidebar: the relay that starts while no added
/// one runs, or the hive.
export function sidebarName(state: MaybeStarting & { mode: Mode }): string {
  const hive = state.hive?.hive_name;
  const starts = severalKinds(state, false).length === 0 ? state.starting?.relay : undefined;
  return starts === undefined ? (hive ?? "") : shownName(starts, knownNames(hive));
}

/// The words at the foot of the sidebar: the mode's, or that a relay is still
/// being started, or that `hivectl` is bringing it back. With more than one
/// relay, how many work.
export function sidebarLabel(state: MaybeStarting & { mode: Mode }): string {
  const kinds = severalKinds(state, works(state));
  if (kinds.length > 0) {
    const working = kinds.filter((kind) => kind === "working");
    return `${working.length} of ${kinds.length} working`;
  }
  if (state.starting) return startLabel(state.starting);
  return relayStarting(state) ? "Starting…" : modeLabel(state.mode);
}

/// The kind those words go with. The mode is Idle during a start, and the
/// sign for Idle would say that nothing happens.
export function sidebarKind(
  state: MaybeStarting & { mode: Mode },
  taskRunning: boolean,
): StatusKind {
  // Of several relays, the one that needs something counts first.
  const kinds = severalKinds(state, taskRunning);
  const first = (["attention", "working", "paused", "idle"] as const).find((kind) =>
    kinds.includes(kind),
  );
  if (first) return first;
  return state.starting || relayStarting(state) ? "working" : statusKind(state.mode, taskRunning);
}

export function windowTitle(mode: Mode, label = modeLabel(mode)): string {
  return `Forager — ${label}`;
}

/// How long a task has run, in words: "less than a minute", "18 min",
/// "1 h 5 min".
export function formatElapsed(seconds: number): string {
  const minutes = Math.floor(Math.max(0, seconds) / 60);
  if (minutes < 1) return "less than a minute";
  if (minutes < 60) return `${minutes} min`;
  const hours = Math.floor(minutes / 60);
  const rest = minutes % 60;
  return rest === 0 ? `${hours} h` : `${hours} h ${rest} min`;
}

export function quotaText(quota: QuotaView | null): string {
  if (!quota) return "Not measured yet";
  return `${quota.percent_remaining}% left · stops at your ${quota.reserve_percent}% reserve`;
}

/// How many new tasks the relay took of those it may take, or the next one may
/// take. Null for a tool that says how much is left.
export function tasksText(state: SimpleState): string | null {
  if (state.task_limit === undefined) return null;
  const tasks = relayRunning(state) ? state.relay?.tasks : undefined;
  // hive counts a task late, so the number is right only between two tasks.
  if (tasks && !tasks.done && state.task) return `Stops after ${newTasks(tasks.limit)}`;
  if (tasks) return `Took ${tasks.taken} of ${newTasks(tasks.limit)}`;
  // One that runs without a count has no limit, whatever is saved by now.
  return state.task_limit === 0 || relayRunning(state)
    ? "No limit on new tasks"
    : `Stops after ${newTasks(state.task_limit)}`;
}

/// The issue or pull request as the relay names it, made readable: a bare
/// number becomes "#123".
export function taskText(task: Pick<TaskView, "issue_or_pr">): string {
  const name = task.issue_or_pr.trim();
  return /^\d+$/.test(name) ? `#${name}` : name;
}

/// An issue or pull request on GitHub.
export interface GitHubTask {
  repository: string;
  number: string;
  address: string;
}

/// Where `task` is on GitHub, which leads on from the address when the number
/// is a pull request's. Null when the hive sent anything but `owner/name` and a
/// number. `issue_address` in the local web server has the same rule.
export function taskOnGitHub(
  task: Pick<TaskView, "repository" | "issue_or_pr">,
): GitHubTask | null {
  const { repository } = task;
  const number = /^#(\d+)$/.exec(taskText(task))?.[1];
  if (!number || !/^[A-Za-z0-9_-]+\/(?!\.\.?$)[A-Za-z0-9._-]+$/.test(repository)) return null;
  return { repository, number, address: `https://github.com/${repository}/issues/${number}` };
}

/// The agent role on the relay's row: the one the running relay asked its
/// hive for, or the one it will ask for at its next start. Null when there
/// is none either way.
export function roleText(state: SimpleState): string | null {
  const next = state.relay_role ?? null;
  if (!state.relay) return next ? `${next} (asked for at the next start)` : null;
  const running = state.relay.role ?? null;
  if (running === next) return running;
  if (running === null) return `None (${next} from the next start)`;
  return next
    ? `${running} (${next} from the next start)`
    : `${running} (none from the next start)`;
}

/// The model and effort on the AI tool card. A running relay keeps what it was
/// started with, so a choice saved since then is named as the next start's.
/// With no relay running, or one that was given none, it is the saved choice.
/// Null when there is neither. A tool that chooses both itself has none, and one
/// that keeps its own effort has no effort here.
export function modelText(state: SimpleState): string | null {
  const { choosesModel, ownEffort, short } = toolInfo(toolOf(state));
  if (choosesModel) return `${short} chooses its model and effort`;
  const next = state.relay_model ?? null;
  const running = relayRunning(state) ? (state.relay?.model ?? null) : null;
  const words = ({ model, effort }: { model: string; effort: string }) =>
    ownEffort ? model : `${model} · effort ${effort}`;
  if (!running) return next ? `Chosen: ${words(next)}` : null;
  const now = `Started with ${words(running)}`;
  if (!next || words(next) === words(running)) return now;
  const change = next.model === running.model ? `effort ${next.effort}` : words(next);
  return `${now} (${change} from the next start)`;
}

/// The Simple View's rows, in the order of the mock-up. `sinceSnapshot` is
/// how many seconds have passed since the state arrived, so the running
/// time keeps counting between snapshots.
export function fields(state: SimpleState, sinceSnapshot = 0): Field[] {
  const task = state.task;
  const isolation = state.relay?.isolation;
  const role = roleText(state);
  return [
    { key: "hive", label: "Hive", value: state.hive?.hive_name ?? "None chosen" },
    // Only a relay with a role has the row: without one the view is as it
    // was before roles.
    ...(role === null ? [] : [{ key: "role" as const, label: "Role", value: role }]),
    { key: "repository", label: "Repository", value: task?.repository ?? "—" },
    { key: "task", label: "Working on", value: task ? taskText(task) : "No task" },
    {
      key: "elapsed",
      label: "Running for",
      value: task
        ? formatElapsed(task.elapsed_seconds + (state.mode === "Paused" ? 0 : sinceSnapshot))
        : "—",
    },
    {
      key: "tool",
      label: "AI tool",
      // Named without a reading too, which a tool may not give before it is
      // signed in to.
      value: state.quota?.tool ?? (state.tool ? toolInfo(state.tool).label : "—"),
    },
    { key: "isolation", label: "Isolation", value: isolation ? `Container (${isolation})` : "—" },
    { key: "quota", label: "Quota", value: tasksText(state) ?? quotaText(state.quota) },
  ];
}

/// Whether the contributor has yet to agree to work for the chosen hive with
/// the chosen AI tool. The service refuses a start until then.
export function consentMissing(state: Pick<SimpleState, "hive" | "setup">): boolean {
  return state.hive !== null && state.setup !== undefined && state.setup.consent !== "Ok";
}

/// The plain-language line under the details: why nothing is running, or
/// what Forager needs, when that is the case. `cards` is true while the page
/// shows a card for each relay, where each card has its own Start and there
/// is no Start contributing.
export function whyLine(state: SimpleState, cards = false): string {
  const start = consentMissing(state)
    ? "Review consent"
    : cards
      ? "Start on a relay's card"
      : "Start contributing";
  const after = afterTaskText(state);
  if (after !== null) return `${after} To go on instead, choose Keep contributing.`;
  // The service gives every Draining state the NoWork reason. That is not
  // why nothing new starts, so the Draining line below is shown instead.
  const placeholder =
    state.mode === "Draining" && state.reason !== null && Object.keys(state.reason)[0] === "NoWork";
  // The service keeps the NoWork reason after a quit. A stopped relay is not
  // waiting for work.
  const stopped = stoppedText(state);
  if (stopped !== null) {
    const next = state.hive ? `choose ${start}` : "choose a hive";
    return `${stopped}. To contribute again, ${next}.`;
  }
  // The steps for agy are on the Status page itself, right below this line.
  if (state.reason?.AgyNotSignedIn)
    return reasonText({
      AgyNotSignedIn: { action: "The relay takes no tasks until you sign in" },
    });
  if (state.reason?.AgySignInNeeded) return reasonText({ AgySignInNeeded: { action: "" } });
  if (state.reason && !placeholder) return reasonText(state.reason);
  // hivectl is bringing the relay back, as an update it makes by itself
  // does: the page says that, not that the relay waits for work.
  if (relayStarting(state)) return "The relay is starting again.";
  switch (state.mode) {
    case "Idle":
      // Nothing was started since the service came up, so nothing waits.
      if (!state.hive) return "Not contributing. To contribute, choose a hive.";
      if (!state.relay && state.relays?.length)
        return `The hive's own relay is not running. To start it, choose ${
          cards && !consentMissing(state) ? "Start on its card" : start
        }.`;
      if (!state.relay) return `Not contributing. To contribute, choose ${start}.`;
      return "Waiting for a task from the hive.";
    case "Draining":
      return noNewTasksText(state);
    case "NeedsAttention":
      return "Forager needs you to act before it can work.";
    default:
      return "";
  }
}

/// `state` with the AI tool named as contributors know it: the name the AI
/// tool list has for it. The service names it as hivectl does: "claude" is
/// Claude Code.
export function withToolName(state: SimpleState): SimpleState {
  const { quota } = state;
  if (quota === null) return state;
  const label = toolInfo(quota.tool).label;
  return label === quota.tool ? state : { ...state, quota: { ...quota, tool: label } };
}

/// One line about what runs without the hive's task, or beside it.
export interface BesideLine {
  words: string;
  /// The pull request, when it names one, and where it is on GitHub.
  name: string;
  link: GitHubTask | null;
  time: string;
}

export function besideLines(state: SimpleState, sinceSnapshot = 0): BesideLine[] {
  return (state.relay?.beside ?? []).map((work, index) => {
    const what = besideWords(work);
    const words =
      state.mode !== "Working"
        ? `Still ${what}`
        : state.task || index > 0
          ? `Also ${what}`
          : capital(what);
    return {
      words,
      name: work.kind === "Repair" ? `${work.repository} · ${taskText(work)}` : "",
      link: work.kind === "Repair" ? taskOnGitHub(work) : null,
      time: `Running for ${formatElapsed(work.elapsed_seconds + sinceSnapshot)}`,
    };
  });
}

/// The same for a screen reader, without the times.
const besideText = (state: SimpleState): string =>
  besideLines(state)
    .map((line) => ` ${[line.words, line.name].filter(Boolean).join(" ")}.`)
    .join("");

/// What to say to a screen reader when the state changes: nothing for a
/// snapshot that only moves the clock on. `cards` is as for `whyLine`.
export function announcement(
  previous: SimpleState | null,
  state: SimpleState,
  cards = false,
): string | null {
  const sameTask =
    previous?.task?.repository === state.task?.repository &&
    previous?.task?.issue_or_pr === state.task?.issue_or_pr;
  const why = whyLine(state, cards);
  const beside = besideText(state);
  const sameWork = sameTask && previous !== null && besideText(previous) === beside;
  if (previous && previous.mode === state.mode && sameWork && whyLine(previous, cards) === why)
    return null;
  let text = `Forager: ${modeLabel(state.mode)}.`;
  if (state.task && statusKind(state.mode, true) === "working") {
    text += ` ${state.task.repository} ${taskText(state.task)}.`;
  }
  text += beside;
  return why ? `${text} ${why}` : text;
}

/// Whether any relay does something: the hive's own, or a named one beside it.
export function taskRunning(state: SimpleState): boolean {
  return [state, ...(state.relays ?? [])].some(works);
}

/// What the quit dialog explains it ends.
export function quitWhat(): string {
  return "Forager stops every relay and then ends completely: the background service and the program behind this tab. A tab left open then says that Forager has quit. Nothing runs until you open Forager again. To keep contributing in the background, only close this tab instead.";
}

/// What the quit dialog says when Forager cannot quit as asked, for `problem`.
export function quitProblem(problem: string, state: SimpleState | null): string {
  // The names are hivectl's, "docs.2" for a copy: they are typed in a terminal.
  const left = (state?.relays ?? []).filter((row) => row.relay && row.relay.status !== "stopped");
  const names =
    left.length > 0 ? left.map((row) => row.name) : [state?.hive?.hive_name ?? "<hive>"];
  const stops = names
    .map((name) => `"hivectl relay stop ${name}"`)
    .join(", ")
    .replace(/, (?=[^,]*$)/, " and ");
  return `Forager has not quit: ${problem.replace(/\.$/, "")}. If you quit anyway, a relay may keep running without Forager and use your AI quota. ${stops} in a terminal ${names.length > 1 ? "stop them" : "stops it"}.`;
}

/// Whether a relay is there to act on. Without one, or with one that has
/// stopped, Pause, "No new tasks" and Stop contributing can do nothing.
export function relayRunning(state: SimpleState): boolean {
  return state.relay !== null && !relayStopped(state);
}

/// The reasons for which the banner has an action of its own, which comes
/// before a start.
const HAS_ACTION = [
  "ConsentNeeded",
  "SetupIncomplete",
  "LoginExpired",
  "LendingPausedAfterRestart",
];

/// What the banner offers in Pause's place while the hive's own relay does not
/// run: to start it, or to choose a hive or give consent first. Null while the relay runs, and
/// when another action comes first. A start needs no saved model: without one
/// the service gives the relay none.
export function startOffer(state: SimpleState): "start" | "choose" | "consent" | null {
  const reason = state.mode === "NeedsAttention" ? Object.keys(state.reason ?? {})[0] : undefined;
  if (relayRunning(state) || state.after_task || HAS_ACTION.includes(reason ?? "")) return null;
  if (!state.hive) return "choose";
  return consentMissing(state) ? "consent" : "start";
}

/// Where a relay that cannot take tasks sends the contributor first, if anywhere.
export function firstStep(state: SimpleState): { href: string; words: string } | null {
  const reason = state.mode === "NeedsAttention" ? state.reason : null;
  if (reason?.ConsentNeeded || startOffer(state) === "consent")
    return { href: "consent.html", words: "Review consent" };
  if (reason?.SetupIncomplete || reason?.LoginExpired)
    return { href: "first-run.html", words: "Open setup checklist" };
  // Preferences has the boxes of this relay's AI tool, when it is known.
  if (reason?.ToolKeyRefused || reason?.KeyLimitReached)
    return { href: `preferences.html#${state.tool ?? ""}`, words: "Open Preferences" };
  return null;
}

/// Whether the Pause control resumes, and whether it can be used at all. The
/// service refuses a pause while a stop waits for its task: a paused task
/// never finishes. And a relay `hivectl` is bringing back has no container
/// to pause.
export function pauseControl(state: SimpleState): { label: "Pause" | "Resume"; disabled: boolean } {
  return {
    label: state.mode === "Paused" ? "Resume" : "Pause",
    disabled: !relayRunning(state) || Boolean(state.after_task) || relayStarting(state),
  };
}
