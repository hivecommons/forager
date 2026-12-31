// What the Status page shows while more than one relay runs: all of them, or one
// on its own. Kept free of the DOM for tests.

import type { JoinedHive } from "./hive-choice.ts";
import { copyOf, knownNames, shownName, withCopies } from "./relay-copies.ts";
import {
  afterTaskText,
  endedText,
  reasonText,
  relayStopped,
  quitBlocked,
  rowReasonText,
  waitsForAgy,
  works,
} from "./relay-status.ts";
import type { Reason, RelaySummary } from "./relay-status.ts";
import { savedTool } from "./relays-model.ts";
import { toolInfo } from "./ai-tool.ts";
import { TILES } from "./tool-tiles.ts";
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

const same = (a: string, b: string): boolean => a.toLowerCase() === b.toLowerCase();

/// The names of all relays of the chosen hive: its own first, then those saved
/// beside it, whether they run or not, then any other that runs or ended by
/// itself. A relay keeps its place when it starts or stops.
export function everyRelay(state: SimpleState | null, joined: JoinedHive[] = []): string[] {
  const own = state && ownName(state);
  if (!state || own === null) return [];
  const live = beside(state).map((row) => row.name);
  const saved = joined.find((hive) => same(hive.name, own))?.relays ?? [];
  const named = saved.map((name) => live.find((each) => same(each, name)) ?? name);
  const names = [...new Set([own, ...named, ...live])].map((name) => ({ name }));
  return withCopies(names, [own, ...saved]).map((row) => row.name);
}

/// The names of the relays the Status page has a part for. Empty while the hive
/// has only its own: then the page is about that one alone.
export function relayNames(state: SimpleState | null, joined: JoinedHive[] = []): string[] {
  const names = everyRelay(state, joined);
  return names.length > 1 ? names : [];
}

/// `state` as if the relay `name` were the only one, so that the page shows it
/// as it shows the hive's own. `joined` says which AI tool it has.
export function viewOf(state: AllState, name: string, joined: JoinedHive[]): SimpleState {
  const rows = [...(state.relays ?? []), ...(state.ended ?? [])];
  // One that is only saved has no row.
  const none = { name, mode: "Idle", relay: null, task: null, reason: null, quota: null };
  const row = (rows.find((each) => each.name === name) ?? none) as RelaySummary & SimpleState;
  if (name === ownName(state))
    return { ...state, relays: [], ended: [], after_task: row?.after_task ?? null };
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
  if (view.mode === "Idle" && !view.relay && !reason && !after_task)
    return `This relay is not running. To start it, choose ${firstStep(view)?.words ?? "Start contributing"}.`;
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

/// One relay's card.
export interface AllRow {
  name: string;
  /// The name for people: "docs 2" for the relay "docs.2".
  shown: string;
  /// Whose relay it is, under its name.
  about: string;
  /// The AI tool it runs, for the logo.
  tool: string;
  /// What it runs with: the AI tool, the model and effort, and the role.
  facts: { label: string; value: string }[];
  /// The relay whose settings it has: a copy has those of its relay.
  settings: string;
  kind: StatusKind;
  label: string;
  /// The task, or why there is none.
  detail: string;
  /// How long the task has run.
  time: string;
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
  /// It runs, so there is a session to look at.
  session: boolean;
  /// It is saved beside the hive's own, and neither it nor a copy of it runs.
  remove: boolean;
  /// Whether "No new tasks" is on for it; null when it cannot be changed now.
  noNewTasks: boolean | null;
  start: "Start" | "Start again" | null;
  /// It ended by itself, and the list says so until told not to.
  dismiss: boolean;
  /// Another relay starts now, and the service starts one at a time.
  wait: boolean;
  /// What comes before a start: where it is done.
  step: { href: string; words: string; primary?: boolean } | null;
}

const toolName = (tool: string): string => TILES[tool]?.name ?? toolInfo(tool).label;

/// The AI tool of the relay `name` and what else it runs with, as `view` has it.
/// hivectl can have a tool saved for the hive: the hive's own relay runs that
/// one, whichever is chosen in Forager.
function runsWith(
  view: SimpleState,
  own: boolean,
  profile: JoinedHive | undefined,
): Pick<AllRow, "tool" | "facts"> {
  const runs = relayRunning(view);
  const chosen = view.tool ?? "claude";
  const fixed = own ? (profile?.own_tools ?? []) : [];
  const follows = fixed.length === 0 || fixed.includes(chosen);
  const tool = follows ? chosen : fixed[0];
  const names = follows ? toolName(tool) : fixed.map(toolName).join(" or ");
  const saved = fixed.length > 0 ? " (saved for this hive)" : "";
  // One that runs keeps what it was started with. What is saved in Forager is
  // for the tool chosen there.
  const model = (runs ? view.relay?.model : null) ?? (follows ? view.relay_model : null);
  const { choosesModel, ownEffort } = toolInfo(tool);
  const effort = model?.effort && !ownEffort ? ` · effort ${model.effort}` : "";
  const role = runs ? view.relay?.role : view.relay_role;
  return {
    tool,
    facts: [
      { label: "AI tool", value: names + saved },
      ...(model?.model && !choosesModel ? [{ label: "Model", value: model.model + effort }] : []),
      { label: "Role", value: role || "None: general work" },
    ],
  };
}

/// `sinceSnapshot` is how many seconds have passed since the state arrived,
/// `pressed` the relay whose start has no answer yet, `joined` says which
/// relays are saved and which AI tool each has, and `names` which to show.
export function allRows(
  state: AllState,
  sinceSnapshot = 0,
  pressed: string | null = null,
  joined: JoinedHive[] = [],
  names = relayNames(state, joined),
): AllRow[] {
  const hive = ownName(state) ?? "";
  const profile = joined.find((each) => same(each.name, hive));
  const known = [...knownNames(hive), ...(profile?.relays ?? [])];
  const live = (state.relays ?? []).map((row) => copyOf(row.name, known).relay);
  return names.map((name) => {
    let view = viewOf(state, name, joined);
    // The card above the list says that, and has the button.
    if (state.not_started_again?.length && view.reason?.LendingPausedAfterRestart)
      view = { ...view, mode: "Idle", reason: null };
    const { task } = view;
    const runs = relayRunning(view);
    const pause = pauseControl(view);
    const { relay, number } = copyOf(name, known);
    const own = same(relay, hive);
    // The state has the role of one that runs in its row.
    const running = state.relays?.find((row) => row.name === name)?.role;
    if (runs && running && view.relay && !view.relay.role)
      view = { ...view, relay: { ...view.relay, role: running } };
    const time = view.mode === "Paused" ? 0 : sinceSnapshot;
    // The button Start is beside it: no line has to name it.
    const idle = !runs && view.mode === "Idle";
    const starts = !runs && (pressed === name || state.starting?.relay === name);
    return {
      name,
      shown: shownName(name, known),
      about:
        number > 1
          ? `Copy ${number} of ${own ? "the hive's own relay" : relay}`
          : own
            ? "The hive's own relay"
            : "A relay you added",
      ...runsWith(view, own, profile),
      settings: relay,
      kind: starts ? "working" : statusKind(view.mode, works(view)),
      label: starts ? "Starting…" : idle ? "Not running" : modeLabel(view.mode),
      detail: task
        ? `${task.repository} ${taskText(task)}`
        : starts
          ? ""
          : idle
            ? whyIdle(view.reason)
            : view.reason?.RelayStopped && name !== ownName(state)
              ? endedText(view.reason)
              : waitsForAgy(view.reason) && !view.after_task
                ? rowReasonText(view.reason!)
                : whyRelay(view),
      time: task ? formatElapsed(task.elapsed_seconds + time) : "",
      task: task && taskOnGitHub(task),
      beside: besideLines(view, sinceSnapshot),
      busy: works(view),
      note: state.copies_short?.[name.toLowerCase()] ?? "",
      why: task && view.mode === "NeedsAttention" && !starts ? whyRelay(view) : "",
      pause: pause.disabled ? null : pause.label,
      stop: runs && state.after_task !== "Quit",
      session: runs,
      remove:
        !own &&
        !starts &&
        Boolean(profile?.relays?.some((each) => same(each, name))) &&
        !live.some((each) => same(each, name)),
      noNewTasks:
        !runs || view.mode === "Paused" || view.after_task || state.after_task === "Quit"
          ? null
          : view.mode === "Draining",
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

/// "docs", "docs and scan", "docs, scan and review".
const list = (names: string[]): string =>
  names.length < 2 ? names.join("") : `${names.slice(0, -1).join(", ")} and ${names.at(-1)}`;

/// What the card above the relays says of all of them: how many work, which
/// ones, and which one needs something. An error of one relay is on its own card.
export function allText(state: SimpleState, rows: AllRow[]): { title: string; detail: string } {
  const of = (count: number, what: string) =>
    `${count} of ${rows.length} relays ${count === 1 ? "is" : "are"} ${what}`;
  const names = (some: AllRow[]) => list(some.map((row) => row.shown));
  const are = (some: AllRow[], what: string) =>
    some.length === 0 ? "" : `${names(some)} ${some.length === 1 ? "is" : "are"} ${what}.`;
  const running = rows.filter((row) => row.session);
  const working = running.filter((row) => row.kind === "working");
  const starting = rows.filter((row) => !row.session && row.kind === "working");
  const attention = rows.filter((row) => row.kind === "attention");
  const hive = ownName(state) ?? "";

  const title =
    working.length > 0
      ? of(working.length, "working")
      : running.length > 0
        ? of(running.length, "running")
        : starting.length > 0
          ? "A relay is starting"
          : "No relay is running";
  // Without the reason of the hive's own relay, unless that stops a quit.
  const waits = afterTaskText(
    quitBlocked(state) ? state : { ...state, reason: { NoWork: { action: "" } } },
  );
  const does = [
    are(working, `working for ${hive}`),
    are(
      running.filter((row) => row.kind === "paused"),
      "paused",
    ),
    are(starting, "starting"),
  ].filter(Boolean);
  if (does.length === 0 && running.length > 0) does.push("No relay has a task right now.");
  if (does.length === 0 && attention.length === 0)
    does.push(`Start a relay below to work for ${hive}.`);
  if (attention.length > 0)
    does.push(`${names(attention)} ${attention.length === 1 ? "needs" : "need"} your attention.`);
  return { title, detail: waits ?? does.join(" ") };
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
        ? "Forager stops every relay and takes no more tasks from the hive. This window stays open. To contribute again, choose Start on the card of a relay."
        : "Forager stops this relay, and it takes no more tasks. The other relays keep going.",
    note: several
      ? "Tasks are running. Choose whether Forager finishes them first or hands them back to the hive now."
      : "A task is running. Choose whether Forager finishes it first or hands it back to the hive now.",
    finish: several ? "Finish the current tasks, then stop" : "Finish the current task, then stop",
    handBack: several ? "Hand the tasks back and stop now" : "Hand the task back and stop now",
  };
}
