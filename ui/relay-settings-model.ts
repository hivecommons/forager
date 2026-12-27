// What the page for the settings of one relay shows and saves, and what the
// Status page says of its limits. Kept free of the DOM for tests.

import type { ModelEffort } from "./default-model.ts";
import type { JoinedHive } from "./hive-choice.ts";
import { HIVECTL_LIMITS, limitText } from "./limits.ts";
import type { RelayLimits } from "./limits.ts";
import { copyOf } from "./relay-copies.ts";
import { savedTool } from "./relays-model.ts";
import { relayRunning } from "./simple-view-model.ts";
import type { SimpleState } from "./simple-view-model.ts";

/// The part of the service's state these settings are in.
export interface SettingsState extends SimpleState {
  relay_roles?: Record<string, string>;
  relay_tools?: Record<string, string>;
  hive_model?: ModelEffort;
  default_model?: ModelEffort;
  default_limits?: RelayLimits;
  hive_limits?: RelayLimits;
  relay_limits?: Record<string, RelayLimits>;
  started_limits?: Record<string, RelayLimits>;
  /// How many of a relay run at once, where that is not 1.
  relay_copies?: Record<string, number>;
}

export interface RelaySettings {
  /// As hivectl has the name.
  name: string;
  /// It is the hive's own relay, which has defaults to follow.
  own: boolean;
  tool: string;
  role: string;
  /// What it has of its own; empty values are what `fallback` is for.
  model: ModelEffort;
  limits: RelayLimits;
  /// The default model; null for a named relay, which has none.
  fallback: ModelEffort | null;
  /// The limits it has without its own.
  base: Required<RelayLimits>;
  /// It runs, so what is saved waits for its next start.
  running: boolean;
  /// How many of it run at once.
  copies: number;
  /// How many run now, also those that finish their last task.
  copiesNow: number;
}

const same = (a: string, b: string): boolean => a.toLowerCase() === b.toLowerCase();

const both = (
  own: RelayLimits | undefined,
  base: Required<RelayLimits>,
): Required<RelayLimits> => ({
  memory_gb: own?.memory_gb ?? base.memory_gb,
  cpus: own?.cpus ?? base.cpus,
});

/// The settings of the relay `name` of the chosen hive, or null when the hive
/// has no such relay.
export function settingsOf(
  state: SettingsState,
  joined: JoinedHive[],
  name: string,
): RelaySettings | null {
  const hive = state.hive?.hive_name;
  if (!hive) return null;
  const none: ModelEffort = { model: "", effort: "" };
  const defaults = both(state.default_limits, HIVECTL_LIMITS);
  const counts = (relay: string, own: number) => ({
    copies: state.relay_copies?.[relay.toLowerCase()] ?? 1,
    copiesNow:
      own +
      (state.relays ?? []).filter(
        (row) => !same(row.name, hive) && same(copyOf(row.name).relay, relay),
      ).length,
  });
  if (same(name, hive))
    return {
      name: hive,
      own: true,
      tool: state.tool ?? "claude",
      role: state.relay_role ?? "",
      model: state.hive_model ?? none,
      limits: state.hive_limits ?? {},
      fallback: state.default_model ?? none,
      base: defaults,
      running: relayRunning(state),
      ...counts(hive, relayRunning(state) ? 1 : 0),
    };
  const profile = joined.find((each) => each.name === hive);
  const saved = profile?.relays?.find((relay) => same(relay, name));
  if (saved === undefined) return null;
  const key = saved.toLowerCase();
  return {
    name: saved,
    own: false,
    tool: savedTool(saved, profile, state.relay_tools) ?? "claude",
    role: state.relay_roles?.[key] ?? "",
    model: profile?.relay_models?.[saved] ?? none,
    limits: state.relay_limits?.[key] ?? {},
    fallback: null,
    base: both(state.hive_limits, defaults),
    running: (state.relays ?? []).some((row) => same(row.name, saved)),
    ...counts(saved, 0),
  };
}

/// The words of the entry of the Model list that chooses no model.
export function noModelText({ own, fallback }: RelaySettings): string {
  if (!own) return "As saved in hivectl";
  return fallback?.model ? `Default (${fallback.model})` : "Choose a model";
}

/// When the settings are used.
export const appliesText = (running: boolean): string =>
  running
    ? "Copies change when you save: new ones start, and a copy you remove finishes its task first. The other settings apply the next time each copy starts."
    : "Used when this relay starts.";

export const settingsSavedText = ({ name, running }: RelaySettings): string =>
  running
    ? `Saved for ${name}. What runs now keeps its model, role and limits until it is stopped and started again.`
    : `Saved for ${name}. Used when it starts.`;

const cpusText = (cpus: number): string => `${cpus} CPU${cpus === 1 ? "" : "s"}`;

/// The limits of the relay `name` in two lines and, while they are not the ones
/// saved, what it gets from its next start. Null when they are not known: the
/// service did not start the relay that runs itself.
export function limitsCard(
  state: SettingsState,
  name: string,
): { memory: string; cpus: string; next: string } | null {
  const hive = state.hive?.hive_name;
  if (!hive || state.default_limits === undefined) return null;
  const ofHive = both(state.hive_limits, both(state.default_limits, HIVECTL_LIMITS));
  const key = name.toLowerCase();
  // A copy has the limits of its relay, and was started with its own.
  const relay = copyOf(name).relay;
  const own = same(name, hive);
  const saved = same(relay, hive)
    ? ofHive
    : both(state.relay_limits?.[relay.toLowerCase()], ofHive);
  const runs = own ? relayRunning(state) : true;
  const started = state.started_limits?.[key];
  if (runs && started === undefined) return null;
  const now = runs ? both(started, HIVECTL_LIMITS) : saved;
  const text = ({ memory_gb, cpus }: Required<RelayLimits>) =>
    `${limitText("memory_gb", memory_gb)}, ${cpusText(cpus)}`;
  return {
    memory: `${limitText("memory_gb", now.memory_gb)} memory`,
    cpus: cpusText(now.cpus),
    next: text(now) === text(saved) ? "" : `From the next start: ${text(saved)}`,
  };
}
