// What the "Your relays" page shows and offers for each relay of the chosen
// hive. Kept free of the DOM for tests.

import type { JoinedHive, ToolRelay } from "./hive-choice.ts";
import { TOOLS } from "./ai-tool.ts";
import { copyOf, knownNames, withCopies } from "./relay-copies.ts";
import {
  endedText,
  relayLine,
  relayStopped,
  roleLine,
  stoppedText,
  waitsForAgy,
  works,
} from "./relay-status.ts";
import type { RelaysState } from "./relay-status.ts";

/// What the page can ask of a named relay.
export type RelayAction = "start" | "pause" | "resume" | "stop" | "finish" | "remove";

export interface RelayRow {
  name: string;
  /// The hive's own relay, which the other pages start and stop.
  own: boolean;
  /// What the relay is doing, in one line.
  text: string;
  actions: RelayAction[];
  /// It waits for a sign-in to agy, whose steps are on the relay's own page.
  signIn?: boolean;
}

export interface RelaysPageState extends RelaysState {
  /// The role saved for each relay, by name, running or not.
  relay_roles?: Record<string, string>;
  /// The AI tool of a relay, where hivectl's own record does not say it.
  relay_tools?: Record<string, string>;
}

/// The words on an action's button. "Stop" says what happens to the task
/// when there is one to choose about.
export function actionLabel(action: RelayAction, taskRunning: boolean): string {
  switch (action) {
    case "start":
      return "Start";
    case "pause":
      return "Pause";
    case "resume":
      return "Resume";
    case "finish":
      return "Finish the task, then stop";
    case "stop":
      return taskRunning ? "Hand the task back and stop" : "Stop";
    case "remove":
      return "Remove";
  }
}

// "Codex (OpenAI): " before what a relay does, when hivectl says which AI tool
// it has saved for that relay. Two tools can have one name there; `added` has
// the tool Forager added such a relay with.
function toolPrefix(
  name: string,
  profile: JoinedHive | undefined,
  added: Record<string, string> = {},
): string {
  const saved = Object.entries(profile?.relay_tools ?? {}).find(([relay]) => sameName(relay, name));
  if (saved === undefined) return "";
  const known = added[name.toLowerCase()] ?? saved[1];
  return `${TOOLS.find((tool) => tool.name === known)?.label ?? known}: `;
}

const sameName = (a: string, b: string): boolean => a.toLowerCase() === b.toLowerCase();

/// The AI tool of the relay `name`, when hivectl says so. Two tools can have one
/// name there: `added`, by relay in lower case, has the one Forager added such a
/// relay with. A service that does not know such tools sends none.
export function savedTool(
  name: string,
  profile: JoinedHive | undefined,
  added: Record<string, string> = {},
): string | undefined {
  const saved = Object.entries(profile?.relay_tools ?? {}).find(([relay]) => sameName(relay, name));
  return saved && (added[name.toLowerCase()] ?? saved[1]);
}

/// The added relays of the chosen hive that run `tool`, and whether Forager
/// runs each or a copy of it.
export function relaysWith(
  state: Pick<RelaysPageState, "hive" | "relays" | "starting" | "relay_tools">,
  joined: JoinedHive[],
  tool: string,
): ToolRelay[] {
  const hive = state.hive?.hive_name;
  if (hive === undefined) return [];
  const profile = joined.find((candidate) => sameName(candidate.name, hive));
  const known = knownNames(hive, joined);
  const running = (state.relays ?? []).map((row) => copyOf(row.name, known).relay);
  if (state.starting) running.push(copyOf(state.starting.relay, known).relay);
  return (profile?.relays ?? [])
    .filter((name) => savedTool(name, profile, state.relay_tools) === tool)
    .map((name) => ({ name, running: running.some((each) => sameName(each, name)) }));
}

/// One row per relay of the chosen hive: its own relay first, then the named
/// relays Forager runs, then those hivectl has saved that Forager does not
/// run. Empty while no hive is chosen.
export function relayPageRows(state: RelaysPageState, joined: JoinedHive[]): RelayRow[] {
  const hive = state.hive?.hive_name;
  if (hive === undefined) return [];
  const supervised = state.relays ?? [];

  const ownRow = supervised.find((row) => row.name === hive);
  const starts = (name: string): boolean => sameName(state.starting?.relay ?? "", name);
  const ownText = starts(hive)
    ? "Starting"
    : state.relay === null || relayStopped(state)
      ? (stoppedText(state) ?? ["Not running.", roleLine(state)].filter(Boolean).join(" "))
      : ownRow
        ? relayLine(ownRow)
        : "Running";
  const ownWaits = ownRow !== undefined && ownText === relayLine(ownRow);
  const rows: RelayRow[] = [
    {
      name: hive,
      own: true,
      text: ownText,
      actions: [],
      ...(ownWaits && waitsForAgy(ownRow.reason) ? { signIn: true } : {}),
    },
  ];

  const profile = joined.find((candidate) => sameName(candidate.name, hive));
  const known = knownNames(hive, joined);
  const named = withCopies(
    supervised.filter((row) => row.name !== hive),
    known,
  );
  for (const row of named) {
    const actions: RelayAction[] = [];
    if (row.mode === "Paused") actions.push("resume");
    else if (row.mode !== "Draining") actions.push("pause");
    // A relay that is draining is finishing its task already.
    if (works(row) && row.mode !== "Draining") actions.push("finish");
    actions.push("stop");
    rows.push({
      name: row.name,
      own: false,
      text: toolPrefix(copyOf(row.name, known).relay, profile, state.relay_tools) + relayLine(row),
      actions,
      ...(waitsForAgy(row.reason) ? { signIn: true } : {}),
    });
  }

  const saved = profile?.relays ?? [];
  for (const name of saved) {
    if (named.some((row) => sameName(row.name, name))) continue;
    if (starts(name)) {
      rows.push({ name, own: false, text: "Starting", actions: [] });
      continue;
    }
    const role = state.relay_roles?.[name.toLowerCase()];
    // One started with hivectl in a terminal may be running: the page only
    // knows that Forager does not run it.
    const ended = state.ended?.find((row) => sameName(row.name, name));
    const why = ended ? endedText(ended.reason) : "Not started by Forager";
    const text = role ? `${why} (role: ${role})` : why;
    // Removing it would stop its copies too.
    const copyRuns = named.some((row) => sameName(copyOf(row.name, known).relay, name));
    rows.push({
      name,
      own: false,
      text: toolPrefix(name, profile, state.relay_tools) + text,
      actions: copyRuns ? ["start"] : ["start", "remove"],
    });
  }
  return rows;
}

/// Whether the named relay `name` does something, so stopping it is a choice.
export function hasTask(state: RelaysPageState, name: string): boolean {
  return (state.relays ?? []).some((row) => row.name === name && works(row));
}
