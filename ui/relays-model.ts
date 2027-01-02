// What the "Your relays" page shows and offers for each relay of the chosen
// hive. Kept free of the DOM for tests.

import type { JoinedHive, ToolRelay } from "./hive-choice.ts";
import { copyOf, knownNames, sameName } from "./relay-copies.ts";
import { works } from "./relay-status.ts";
import type { RelaysState } from "./relay-status.ts";

export interface RelaysPageState extends RelaysState {
  /// The role saved for each relay, by name, running or not.
  relay_roles?: Record<string, string>;
  /// The AI tool of a relay, where hivectl's own record does not say it.
  relay_tools?: Record<string, string>;
  /// Whether the contributor has agreed to what Forager will do; the service
  /// refuses a start until then.
  setup?: { consent: "Ok" | { Missing: { fix: string } } };
}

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

/// Whether the named relay `name` does something, so stopping it is a choice.
export function hasTask(state: RelaysPageState, name: string): boolean {
  return (state.relays ?? []).some((row) => row.name === name && works(row));
}
