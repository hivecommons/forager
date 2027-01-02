// What the Status page shows while more than one relay runs: all of them, or one
// on its own. Kept free of the DOM for tests.

import type { JoinedHive } from "./hive-choice.ts";
import { copyOf, knownNames, sameName, shownName, withCopies } from "./relay-copies.ts";
import {
  afterTaskText,
  endedText,
  reasonText,
  relayStarting,
  rowReasonText,
  waitsForAgy,
  works,
} from "./relay-status.ts";
import type { Reason, RelaySummary } from "./relay-status.ts";
import { savedTool } from "./relays-model.ts";
import { toolInfo } from "./ai-tool.ts";
import {
  besideLines,
  firstStep,
  formatElapsed,
  modeLabel,
  pauseControl,
  relayRunning,
  startOffer,
  statusKind,
  taskOnGitHub,
  taskText,
  whyLine,
  withToolName,
} from "./simple-view-model.ts";
import type { BesideLine, GitHubTask, SimpleState, StatusKind } from "./simple-view-model.ts";

/// The state as the service sends it, with what the page needs of every relay.
export interface AllState extends SimpleState {
  /// The role saved for each relay, by name in lower case.
  relay_roles?: Record<string, string>;
  /// The AI tool of a relay, where hivectl's own record does not say it.
  relay_tools?: Record<string, string>;
  /// Why fewer copies of a relay run than were asked for, by its name in lower
  /// case.
  copies_short?: Record<string, string>;
  /// How many copies of a relay run, by its name in lower case, when not one.
  relay_copies?: Record<string, number>;
  /// The relays that ran until a restart and have not started again, copies too,
  /// while another relay runs.
  not_started_again?: string[];
}

const ownName = (state: SimpleState): string | null => state.hive?.hive_name ?? null;

/// The relays beside the hive's own that run, and those that ended by themselves.
const beside = (state: SimpleState): RelaySummary[] =>
  [...(state.relays ?? []), ...(state.ended ?? [])].filter((row) => row.name !== ownName(state));

/// The names of the relays the page has a part for: the hive's own, each named
/// one that runs, each that ended by itself, and each whose start is under way,
/// so that a start counts as a relay of the hive. Empty while there is no named
/// one: then the page is about the hive's own relay alone.
export function relayNames(state: SimpleState | null): string[] {
  const own = state && ownName(state);
  if (!state || own === null) return [];
  const named = beside(state);
  // A relay that is only starting has no row yet, but Stop of another relay
  // must leave its start alone, so the page knows it is there.
  const starts = state.starting?.relay;
  const only =
    starts !== undefined && starts !== own && !named.some((row) => sameName(row.name, starts))
      ? [{ name: starts }]
      : [];
  const all = [...named, ...only];
  return all.length === 0
    ? []
    : withCopies([{ name: own }, ...all], [own]).map((row) => row.name);
}

/// `state` as if the relay `name` were the only one, so that the page shows it
/// as it shows the hive's own. `joined` says which AI tool it has.
export function viewOf(state: AllState, name: string, joined: JoinedHive[]): SimpleState {
  const rows = [...(state.relays ?? []), ...(state.ended ?? [])];
  // A relay whose start is under way has no row yet; its part of the page is
  // the start alone.
  const row = (rows.find((each) => each.name === name) ?? {
    name,
    mode: "Idle",
    relay: null,
    task: null,
    reason: null,
    quota: null,
  }) as RelaySummary & SimpleState;
  if (name === ownName(state))
    return { ...state, relays: [], ended: [], after_task: row.after_task ?? null };
  const tasks = row.relay?.tasks;
  const profile = joined.find((hive) => hive.name === ownName(state));
  // A copy has the AI tool and the model of its relay.
  const saved = copyOf(name, knownNames(ownName(state), joined)).relay;
  const own = saved === ownName(state);
  const tool = own ? state.tool : (savedTool(saved, profile, state.relay_tools) ?? row.quota?.tool);
  // One that runs without a count has no limit.
  const uncounted = row.relay !== null && tool !== undefined && toolInfo(tool).countsTasks;
  return withToolName({
    ...state,
    mode: row.mode,
    relay: row.relay,
    task: row.task,
    reason: row.reason,
    quota: row.quota,
    after_task: row.after_task ?? null,
    taken_away: takenAway(state, name),
    starting: null,
    relays: [],
    ended: [],
    relay_role: own ? state.relay_role : (state.relay_roles?.[saved.toLowerCase()] ?? null),
    // What hivectl has saved for it. An older hivectl does not say.
    relay_model: own ? state.relay_model : (profile?.relay_models?.[saved] ?? null),
    tool,
    task_limit: tasks?.limit ?? (uncounted ? 0 : undefined),
  });
}

/// Whether `name` is a copy above the number that was chosen for its relay. It
/// goes after its task, and the service does not take that back.
function takenAway(state: AllState, name: string): boolean {
  const { relay, number } = copyOf(name, knownNames(ownName(state)));
  return number > (state.relay_copies?.[relay.toLowerCase()] ?? 1);
}

/// Whether "Keep contributing" does something for the relays together.
export function canKeep(state: AllState): boolean {
  const waits = (state.relays ?? []).filter((row) => row.after_task);
  const goes = waits.length > 0 && waits.every((row) => takenAway(state, row.name));
  return Boolean(state.after_task) && !goes;
}

/// Why the relay shown does what it does, when others run beside it.
export function whyRelay(view: SimpleState): string {
  const { after_task, reason, taken_away } = view;
  if (after_task === "Quit" && taken_away) return afterTaskText(view)!;
  if (after_task !== "Stop") return whyLine(view);
  const other = reason !== null && !reason.NoWork ? ` ${reasonText(reason)}` : "";
  return taken_away
    ? `This relay stops when its task is done, because you chose fewer copies.${other}`
    : `This relay stops when its task is done.${other} To go on instead, choose Keep contributing.`;
}

/// Why a relay that does not run ended: nothing for one that was stopped. What
/// to do is left out, since its row has the button Start.
function whyIdle(reason: Reason | null): string {
  const [code, detail] = Object.entries(reason ?? {})[0] ?? [];
  return code === undefined || code === "NoWork"
    ? ""
    : reasonText({ [code]: { ...detail, action: "" } });
}

/// One relay in the list of all.
export interface AllRow {
  name: string;
  /// The name for people: "docs 2" for the relay "docs.2".
  shown: string;
  kind: StatusKind;
  label: string;
  /// The task, or why there is none.
  detail: string;
  task: GitHubTask | null;
  beside: BesideLine[];
  /// It has a task, also one that is not on GitHub.
  busy: boolean;
  note: string;
  /// Why it needs attention, when the task is already in the place of that.
  why: string;
  /// The buttons it has.
  pause: "Pause" | "Resume" | null;
  stop: boolean;
  start: "Start" | "Start again" | null;
  /// It ended by itself, and the list says so until told not to.
  dismiss: boolean;
  /// Another relay starts now, and the service starts one at a time.
  wait: boolean;
  /// What comes before a start: where it is done.
  step: { href: string; words: string; primary?: boolean } | null;
}

/// `sinceSnapshot` is how many seconds have passed since the state arrived,
/// `pressed` the relay whose start has no answer yet, and `joined` says which AI
/// tool each relay has.
export function allRows(
  state: AllState,
  sinceSnapshot = 0,
  pressed: string | null = null,
  joined: JoinedHive[] = [],
): AllRow[] {
  return relayNames(state).map((name) => {
    let view = viewOf(state, name, joined);
    // The card above the list says that, and has the button.
    if (state.not_started_again?.length && view.reason?.LendingPausedAfterRestart)
      view = { ...view, mode: "Idle", reason: null };
    const { task } = view;
    const runs = relayRunning(view);
    const pause = pauseControl(view);
    // One that runs keeps the role it was started with.
    const role = runs
      ? (view.relay?.role ?? state.relays?.find((row) => row.name === name)?.role)
      : view.relay_role;
    const time = view.mode === "Paused" ? 0 : sinceSnapshot;
    // The button Start is beside it: no line has to name it.
    const idle = !runs && view.mode === "Idle";
    const starts = !runs && (pressed === name || state.starting?.relay === name);
    // hivectl is bringing the relay back, as an update it makes by itself
    // does: the row says that, and Pause cannot reach the container.
    const coming = relayStarting(view);
    return {
      name,
      shown: shownName(name, knownNames(ownName(state))),
      kind: starts || coming ? "working" : statusKind(view.mode, works(view)),
      label: starts || coming ? "Starting…" : idle ? "Not running" : modeLabel(view.mode),
      detail: task
        ? `${task.repository} · ${taskText(task)}`
        : starts || coming
          ? ""
          : idle
            ? whyIdle(view.reason)
            : view.reason?.RelayStopped && name !== ownName(state)
              ? endedText(view.reason)
              : waitsForAgy(view.reason) && !view.after_task
                ? rowReasonText(view.reason!)
                : whyRelay(view),
      task: task && taskOnGitHub(task),
      beside: besideLines(view, sinceSnapshot),
      busy: works(view),
      note: [
        task
          ? `Running for ${formatElapsed(task.elapsed_seconds + time)}`
          : (besideLines(view, sinceSnapshot)[0]?.time ?? ""),
        role ? `Role: ${role}` : "",
        state.copies_short?.[name.toLowerCase()] ?? "",
      ]
        .filter(Boolean)
        .join(" · "),
      why: task && view.mode === "NeedsAttention" && !starts ? whyRelay(view) : "",
      pause: pause.disabled ? null : pause.label,
      stop: runs && state.after_task !== "Quit",
      start: starts
        ? null
        : view.reason?.LendingPausedAfterRestart
          ? "Start again"
          : startOffer(view) === "start"
            ? "Start"
            : null,
      dismiss: !starts && Boolean(state.ended?.some((row) => row.name === name)),
      wait: pressed !== null || Boolean(state.starting),
      step: starts
        ? null
        : waitsForAgy(view.reason)
          ? { href: `#relay=${encodeURIComponent(name)}`, words: "Sign in", primary: true }
          : firstStep(view),
    };
  });
}

/// The words of the question before a stop: of the relay `name`, of all, or of
/// the hive's own relay when it runs `alone`. `known` is as in `shownName`.
export function stopQuestion(
  name: string | null,
  tasks: number,
  alone = false,
  known: readonly string[] = [],
): { heading: string; what: string; note: string; finish: string; handBack: string } {
  const several = tasks > 1;
  return {
    heading: alone
      ? "Stop contributing?"
      : name === null
        ? "Stop all relays?"
        : `Stop ${shownName(name, known)}?`,
    what: alone
      ? "Forager stops the relay and takes no more tasks from the hive. This window stays open, and Forager's background service keeps running without a relay. To contribute again, choose Start contributing on this page."
      : name === null
        ? "Forager stops every relay and takes no more tasks from the hive. This window stays open. To contribute again, choose Start on a relay's card on this page."
        : "Forager stops this relay, and it takes no more tasks. The other relays keep going.",
    note: several
      ? "Tasks are running. Choose whether Forager finishes them first or hands them back to the hive now."
      : "A task is running. Choose whether Forager finishes it first or hands it back to the hive now.",
    finish: several ? "Finish the current tasks, then stop" : "Finish the current task, then stop",
    handBack: several ? "Hand the tasks back and stop now" : "Hand the task back and stop now",
  };
}
