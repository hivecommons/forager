// A card for each relay of the chosen hive, the same on Your relays and on
// Status: what the relay is, what it does, and the buttons it offers. Kept
// free of the DOM for tests.

import { toolInfo, toolOf } from "./ai-tool.ts";
import type { JoinedHive } from "./hive-choice.ts";
import { copyOf, knownNames, sameName, shownName, withCopies } from "./relay-copies.ts";
import { savedTool } from "./relays-model.ts";
import {
  endedText,
  reasonText,
  relayStarting,
  relayStopped,
  rowReasonText,
  works,
} from "./relay-status.ts";
import type { RelaySummary, RelaysState } from "./relay-status.ts";
import {
  besideLines,
  formatElapsed,
  modeLabel,
  statusKind,
  taskOnGitHub,
  taskText,
} from "./simple-view-model.ts";
import type { SimpleState, StatusKind, TaskView } from "./simple-view-model.ts";

/// What a card's button asks for. "session", "settings", "sign-in" and
/// "dismiss" are links and pages of their own, decided where the card is
/// shown; the model only names what both pages ask the service for in the
/// same words.
export type CardAction = "start" | "pause" | "resume" | "stop" | "remove";

/// One relay's card, as both pages show it.
export interface RelayCard {
  /// The relay's name as hivectl has it.
  name: string;
  /// The name for people: "docs 2" for the second copy of "docs".
  shown: string;
  /// The hive's own relay, which the service knows without a name.
  own: boolean;
  /// The chip's colour.
  kind: StatusKind;
  /// The chip's words: "Working", "Not running", "Paused", …
  state: string;
  /// The service's name of the AI tool the relay will really run.
  tool: string;
  /// The hive has the tool saved as its own, so the card says so.
  savedForHive: boolean;
  /// The model and effort line, or null when there is none: a tool that
  /// chooses them itself, or no choice saved.
  model: string | null;
  /// The agent role, or null when the relay asks for none.
  role: string | null;
  /// The task with its running time, while the relay works on one.
  task: {
    words: string;
    address: string | null;
    repository: string;
    number: string;
    time: string;
  } | null;
  /// What the relay does beside its task: a repair of one of the
  /// contributor's pull requests, or a look at all of them.
  beside: {
    words: string;
    name: string;
    address: string | null;
    repository: string;
    number: string;
    time: string;
  }[];
  /// Why the relay does nothing, when its state has words for it.
  why: string | null;
  /// Why fewer copies of the relay run than were asked for, when hivectl
  /// says so; on the hive's own card, why its relay cannot run the AI tool
  /// the card names.
  note: string | null;
  /// An error of this relay, on its card only. The page fills it in.
  error: string | null;
  /// The buttons that send a command or ask a question, in the order of the
  /// approved look.
  actions: CardAction[];
  /// It waits for a sign-in to agy, whose steps are on the relay's own page.
  signIn: boolean;
  /// Where the relay sends the contributor first, when its key was refused
  /// or used up: the boxes of its AI tool in Preferences.
  step: { href: string; words: string } | null;
  /// It ended by itself, and the card says so until told not to (Status).
  dismiss: boolean;
  /// The relay whose Settings page a copy shares with its relay.
  settings: string;
  /// A start is under way, so Start cannot be used again meanwhile.
  wait: boolean;
  /// The relay runs, also paused or waiting for a task, or its start is under
  /// way.
  runs: boolean;
}

/// What both pages read of the service's state. Each has its own name for the
/// same snapshot; the fields here are on both.
export interface CardsState extends RelaysState {
  /// The role saved for each relay, by name in lower case.
  relay_roles?: Record<string, string>;
  /// The AI tool of a relay, where hivectl's own record does not say it.
  relay_tools?: Record<string, string>;
  /// How many copies of a relay run, by its name in lower case, when not one.
  relay_copies?: Record<string, number>;
  /// Why fewer copies of a relay run than were asked for, by name in lower
  /// case.
  copies_short?: Record<string, string>;
  /// The relays that ran until a restart and have not started again, copies
  /// too, while another relay runs.
  not_started_again?: string[];
  /// The AI tool the chosen hive has of its own, and the one of every hive
  /// without its own.
  hive_tool?: string;
  defaults?: { tool: string } | null;
  /// The limits this service last started each relay with, by name in lower
  /// case: there is an entry for every relay it started, also once it stops.
  started_limits?: Record<string, unknown>;
}

/// The AI tool the hive's own relay will really run: the one the service
/// starts it with, the same one its Settings page changes. The same tool the
/// Hives page shows for the hive, so the two agree.
export function ownTool(state: CardsState): string {
  return toolOf(state);
}

/// Why the hive's own relay cannot run the tool its card names, or null when
/// it can: hivectl has another tool saved for the hive, and that one wins, so
/// the service refuses the start. Said before Start is pressed, as the Hives
/// page says it.
export function ownToolNote(profile: JoinedHive | undefined, tool: string): string | null {
  const saved = profile?.own_tools ?? [];
  if (saved.length === 0 || saved.includes(tool)) return null;
  const kind = relayKind(tool);
  const names = saved.map(relayKind).join(" or ");
  return `${names} is saved for this hive in hivectl, so its own relay cannot run ${kind}. Choose ${names} on the Hives page, or add a relay for ${kind}.`;
}

/// The name of `tool` as a kind of relay: "Codex", not "Codex (OpenAI)".
const relayKind = (tool: string): string => toolInfo(tool).label.replace(/ \(.*\)$/, "");

/// The model and effort in the card's words, or null when the tool chooses
/// them itself or nothing is saved for that tool.
function modelLine(tool: string, saved?: { model: string; effort: string } | null): string | null {
  if (toolInfo(tool).choosesModel || !saved) return null;
  return toolInfo(tool).ownEffort ? saved.model : `${saved.model} · effort ${saved.effort}`;
}

/// What the relay does beside its task, with where each one is on GitHub.
function besideOf(
  row: { mode: SimpleState["mode"]; relay: RelaySummary["relay"]; task: TaskView | null },
  sinceSnapshot: number,
): RelayCard["beside"] {
  return besideLines({ ...row, relay: row.relay } as SimpleState, sinceSnapshot).map((line) => ({
    words: line.words,
    name: line.name,
    address: line.link?.address ?? null,
    repository: line.link?.repository ?? "",
    number: line.link?.number ?? "",
    time: line.time,
  }));
}

/// The task with its running time, or null when the relay has none. A paused
/// task does not go on: its time stands still until it works again.
function taskLine(
  row: { task?: object | null; mode?: SimpleState["mode"] },
  sinceSnapshot: number,
): RelayCard["task"] {
  const task = row.task as TaskView | null;
  if (!task) return null;
  const onGitHub = taskOnGitHub(task);
  const gone = row.mode === "Paused" ? 0 : sinceSnapshot;
  return {
    words: `${task.repository} ${taskText(task)}`,
    address: onGitHub?.address ?? null,
    repository: onGitHub?.repository ?? task.repository,
    number: onGitHub?.number ?? "",
    time: `Running for ${formatElapsed((task.elapsed_seconds ?? 0) + gone)}`,
  };
}

/// One card for the hive's own relay. `row` is its row in the state's list of
/// relays when it runs; the state's own fields are about it too.
function ownCard(
  state: CardsState,
  row: RelaySummary | undefined,
  profile: JoinedHive | undefined,
  sinceSnapshot: number,
): RelayCard {
  const hive = state.hive!.hive_name;
  const starts = state.starting?.relay === hive;
  // hivectl is bringing the relay back, as an update it makes by itself
  // does: the card says that, and only Stop can be used meanwhile.
  const coming = !starts && relayStarting(state);
  // The state's own fields are about the hive's own relay: `relay` is its
  // container once it runs.
  const runs = !starts && !relayStopped(state) && (state.relay !== null || row !== undefined);
  const about = row ?? state;
  const tool = ownTool(state);
  const attention = !runs && !starts && state.mode === "NeedsAttention";
  const actions: CardAction[] = [];
  if (coming) {
    actions.push("stop");
  } else if (runs) {
    actions.push(state.mode === "Paused" ? "resume" : "pause");
    actions.push("stop");
  } else {
    // A start that is refused says why, so the button is always there. While
    // the relay starts, the same button only waits: Pause and Stop are for a
    // relay that runs, and Cancel is on the start's own card.
    actions.push("start");
  }
  return {
    name: hive,
    shown: hive,
    own: true,
    kind: starts || coming ? "working" : statusKind(state.mode, works(about)),
    state:
      starts || coming
        ? "Starting…"
        : attention
          ? "Needs attention"
          : runs
            ? modeLabel(state.mode)
            : "Not running",
    tool,
    savedForHive: state.hive_tool !== undefined,
    model: modelLine(tool, state.relay_model),
    role: state.relay_role ?? null,
    task: works(about) ? taskLine(about, sinceSnapshot) : null,
    beside: besideOf(
      { mode: state.mode, relay: state.relay, task: state.task as TaskView | null },
      sinceSnapshot,
    ),
    // Why the relay does nothing, in the same words as the card of an added
    // one: a relay that runs and has no task says its reason, one that needs
    // attention says all of it, also once it ended by itself. A stop the
    // person asked for is only not running.
    why:
      runs
        ? state.mode === "NeedsAttention" && state.reason
          ? rowReasonText(state.reason)
          : state.mode === "Idle" && !works(about)
            ? idleWhy(state.reason)
            : null
        : starts || !state.reason || (relayStopped(state) && !attention)
          ? null
          : rowReasonText(state.reason),
    error: null,
    note: ownToolNote(profile, tool),
    settings: hive,
    actions,
    signIn: runs && waitsAgy(state.reason),
    // Where its key was refused or used up, the card leads to the boxes of
    // its AI tool, as an added relay's card does; a page whose banner already
    // offers that leaves the step off the card.
    step: keyStep(row ?? state, starts, tool),
    dismiss: false,
    wait: Boolean(state.starting) || starts,
    runs: runs || starts,
  };
}

/// The way to the boxes of the relay's AI tool in Preferences, while its key
/// was refused or has nothing left. `row` is the relay's own fields, which the
/// state's are for the hive's own relay.
function keyStep(
  row: { mode: RelaySummary["mode"]; reason: RelaySummary["reason"] } | undefined,
  starts: boolean,
  tool: string,
): RelayCard["step"] {
  const reason = row?.mode === "NeedsAttention" && !starts ? row.reason : null;
  if (!reason?.ToolKeyRefused && !reason?.KeyLimitReached) return null;
  return { href: `preferences.html#${tool}`, words: "Open Preferences" };
}

/// Whether this service started the relay `name`, also when it has stopped
/// since.
const startedHere = (state: CardsState, name: string): boolean =>
  state.started_limits?.[name.toLowerCase()] !== undefined;

const waitsAgy = (reason: RelaySummary["reason"]): boolean =>
  Boolean(reason?.AgyNotSignedIn || reason?.AgySignInNeeded);

/// Why a relay that runs has no task, in the words its reason has for it. The
/// action a page adds to a reason is left off where the card has the button.
function idleWhy(reason: RelaySummary["reason"]): string | null {
  const [code, detail] = Object.entries(reason ?? {})[0] ?? [];
  if (code === undefined) return null;
  return reasonText({ [code]: { ...detail, action: "" } });
}

/// One card for a relay beside the hive's own: one that runs (a copy has a
/// card of its own), one that ended by itself, or one that is saved and does
/// not run.
function namedCard(
  state: CardsState,
  profile: JoinedHive | undefined,
  name: string,
  row: RelaySummary | undefined,
  ended: boolean,
  sinceSnapshot: number,
  remove: boolean,
  known: string[] = knownNames(state.hive?.hive_name),
): RelayCard {
  const { relay } = copyOf(name, known);
  const starts = state.starting?.relay === name;
  // hivectl is bringing the relay back, as an update it makes by itself
  // does: the card says that, and only Stop can be used meanwhile.
  const coming = !starts && !ended && row !== undefined && relayStarting(row);
  const tool = savedTool(relay, profile, state.relay_tools) ?? row?.quota?.tool ?? toolOf(state);
  // A row in the state's list of relays runs, also when it reports no
  // container of its own; one that ended by itself does not.
  const runs = !starts && row !== undefined && !ended && row.relay?.status !== "stopped";
  // One that ended by itself and needs attention says so, as its row did.
  const attention = !starts && !runs && ended && row?.mode === "NeedsAttention";
  const actions: CardAction[] = [];
  if (coming) {
    actions.push("stop");
  } else if (runs) {
    actions.push(row!.mode === "Paused" ? "resume" : "pause");
    actions.push("stop");
  } else {
    actions.push("start");
    // Remove is only on Your relays, only for a relay that does not run nor
    // starts, and only while no copy of it runs either.
    const copyRuns = (state.relays ?? []).some(
      (each) => each.name !== name && copyOf(each.name, known).relay === relay,
    );
    if (remove && !copyRuns && !starts) actions.push("remove");
  }
  return {
    name,
    shown: shownName(name, known),
    own: false,
    kind:
      starts || coming
        ? "working"
        : runs
          ? statusKind(row!.mode, works(row!))
          : attention
            ? "attention"
            : row && row.reason && !ended
              ? statusKind(row.mode, false)
              : "idle",
    state:
      starts || coming
        ? "Starting…"
        : runs
          ? modeLabel(row!.mode)
          : attention
            ? "Needs attention"
            : "Not running",
    tool,
    savedForHive: false,
    model: modelLine(tool, profile?.relay_models?.[relay]),
    role: row?.role ?? state.relay_roles?.[relay.toLowerCase()] ?? null,
    task: runs && works(row!) ? taskLine(row!, sinceSnapshot) : null,
    beside: runs
      ? besideOf(
          { mode: row!.mode, relay: row!.relay, task: row!.task as TaskView | null },
          sinceSnapshot,
        )
      : [],
    // Why it does nothing: a relay that runs and has no task says its reason,
    // one that needs attention says all of it, one that ended by itself says
    // so, and one saved with hivectl that Forager did not start says that. One
    // that Forager started and stopped again is only not running.
    why:
      ended && !runs
        ? endedText(row?.reason ?? null)
        : runs
          ? row!.mode === "NeedsAttention" && row!.reason
            ? rowReasonText(row!.reason)
            : row!.mode === "Idle" && !works(row!)
              ? idleWhy(row!.reason)
              : null
          : !starts && row === undefined && !startedHere(state, name)
            ? "Not started by Forager"
            : null,
    error: null,
    note: state.copies_short?.[name.toLowerCase()] ?? null,
    settings: relay,
    actions,
    signIn: runs && waitsAgy(row?.reason ?? null),
    step: keyStep(row, starts, tool),
    dismiss: ended && !runs && !starts,
    wait: Boolean(state.starting) || starts,
    runs: runs || starts,
  };
}

/// One card for each relay of the chosen hive, the hive's own first: those
/// that run (their copies behind them), those that ended by themselves, and
/// those hivectl has saved that Forager does not run. Empty while no hive is
/// chosen. `remove` is true on Your relays only; `sinceSnapshot` is how many
/// seconds have passed since the state arrived, so a task's running time
/// keeps counting between snapshots.
export function relayCards(
  state: CardsState,
  joined: JoinedHive[],
  sinceSnapshot = 0,
  remove = false,
): RelayCard[] {
  const hive = state.hive?.hive_name;
  if (!hive) return [];
  const profile = joined.find((candidate) => sameName(candidate.name, hive));
  const known = knownNames(hive, joined);

  const supervised = withCopies(
    (state.relays ?? []).filter((row) => row.name !== hive),
    known,
  );
  const ended = withCopies(
    (state.ended ?? []).filter((row) => row.name !== hive),
    known,
  );
  // hivectl and the service may write one relay's name in different cases, so
  // a saved name is compared without regard to case, as the rows the cards
  // replaced did: a running relay must not get a second, "not started" card.
  const has = (name: string): boolean =>
    supervised.some((row) => sameName(row.name, name)) ||
    ended.some((row) => sameName(row.name, name)) ||
    sameName(state.starting?.relay ?? "", name);

  const cards: RelayCard[] = [
    ownCard(
      state,
      (state.relays ?? []).find((row) => row.name === hive),
      profile,
      sinceSnapshot,
    ),
  ];
  for (const row of [...supervised, ...ended]) {
    if (cards.some((card) => card.name === row.name)) continue;
    // A relay that runs again after it ended is not "ended" any more.
    const endedOnly =
      ended.some((each) => each.name === row.name) &&
      !supervised.some((each) => each.name === row.name);
    cards.push(namedCard(state, profile, row.name, row, endedOnly, sinceSnapshot, remove, known));
  }
  // A relay whose start is under way has a card before it runs.
  if (state.starting && state.starting.relay !== hive) {
    const name = state.starting.relay;
    if (!cards.some((card) => card.name === name))
      cards.push(namedCard(state, profile, name, undefined, false, sinceSnapshot, remove, known));
  }
  // A relay hivectl has saved that Forager does not run, and that did not
  // end by itself just now: not started, or started in a terminal.
  for (const name of profile?.relays ?? []) {
    if (has(name) || cards.some((card) => sameName(card.name, name))) continue;
    cards.push(namedCard(state, profile, name, undefined, false, sinceSnapshot, remove, known));
  }
  return cards;
}

/// What the Status page says above the cards while the page is about all the
/// relays: how many work, and which relay that is. While no relay runs nor
/// starts, it says so and how to start one, and there is nothing to stop.
export function summaryText(
  cards: RelayCard[],
  hive: string,
): { count: string; working: string; active: boolean; running: boolean } {
  if (!cards.some((card) => card.runs))
    return {
      count: "No relay is running",
      active: true,
      running: false,
      working: `Start a relay below to work for ${hive}.`,
    };
  const working = cards.filter((card) => card.kind === "working");
  const total = cards.length;
  const count = `${working.length} of ${total} relay${total === 1 ? "" : "s"} ${
    working.length === 1 ? "is" : "are"
  } working`;
  const active = working.length > 0;
  if (working.length === 1)
    return { count, active, running: true, working: `${working[0].shown} is working for ${hive}.` };
  if (working.length > 1)
    return { count, active, running: true, working: `They work for ${hive}.` };
  return { count, active, running: true, working: `None of them works for ${hive}.` };
}
