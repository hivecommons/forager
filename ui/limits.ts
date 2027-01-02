// The memory and CPU limits of a relay's container: the defaults, on the
// Preferences page, and a hive's own, on the Hives page.
import { invoke } from "./commands.ts";

/// What the service keeps. A limit that is missing was not chosen.
export interface RelayLimits {
  memory_gb?: number;
  cpus?: number;
}
export type Limit = keyof RelayLimits;

/// This computer's memory in GB, and its processors. null is not known.
export interface Computer {
  memory_gb: number | null;
  free_memory_gb: number | null;
  cpus: number | null;
}

/// The limits hivectl uses when none is chosen.
export const HIVECTL_LIMITS = { memory_gb: 4, cpus: 2 } as const;

const CHOICES = {
  memory_gb: [4, 5, 6, 7, 8, 10, 12, 16, 24, 32, 48, 64],
  cpus: [1, 2, 3, 4, 6, 8, 12, 16],
} as const;

export function limitText(limit: Limit, value: number): string {
  return limit === "memory_gb" ? `${value} GB` : String(value);
}

/// The limits to choose from: those this computer can give, and `kept`, the
/// ones in use, whatever it can give.
export function limitOptions(limit: Limit, computer: Computer | null, kept: number[]): number[] {
  const most = computer?.[limit] ?? Infinity;
  const fitting = CHOICES[limit].filter((value) => value <= most);
  return [...new Set([...fitting, ...kept])].sort((a, b) => a - b);
}

/// What to say about this computer's memory, or "" when it is not known.
export function memoryRoomText(computer: Computer | null): string {
  const free = computer?.free_memory_gb ?? null;
  return free === null ? "" : `This computer has room for ${free} GB.`;
}

/// What to say once `what` is saved, for `hive` or as a default. hivectl does
/// not change a relay that is already up.
export function limitsSavedText(
  hive: string | null,
  relayRunning: boolean,
  what = "limits",
): string {
  const saved = `Saved ${hive === null ? "as the default" : `for ${hive}`}. Used from the next start.`;
  return relayRunning
    ? `${saved} The relay running now keeps its ${what} until it is stopped and started again.`
    : saved;
}

/// Fill `select` with `entries`, each a value and its text, and keep what is
/// picked. An unchanged list is left alone, so it does not close while the
/// contributor has it open.
export function fillList(select: HTMLSelectElement, entries: [string, string][]): void {
  const now = Array.from(select.options, (option) => `${option.value}=${option.text}`);
  if (entries.map((entry) => entry.join("=")).join("\n") === now.join("\n")) return;
  const picked = select.value;
  select.replaceChildren(
    ...entries.map(([value, text]) =>
      Object.assign(document.createElement("option"), { value, text }),
    ),
  );
  select.value = picked;
}

/// Fill `select` and choose the value in use. With `fallback`, the default, its
/// first entry follows that default.
export function showLimit(
  select: HTMLSelectElement,
  limit: Limit,
  chosen: number | undefined,
  computer: Computer | null,
  fallback?: number,
): void {
  const kept = chosen === undefined ? [] : [chosen];
  const entries = limitOptions(limit, computer, kept).map((n): [string, string] => [
    String(n),
    limitText(limit, n),
  ]);
  if (fallback !== undefined) entries.unshift(["", `Default (${limitText(limit, fallback)})`]);
  fillList(select, entries);
  select.value = chosen === undefined ? "" : String(chosen);
}

/// null where it cannot be read: every choice is offered then.
export function readComputer(): Promise<Computer | null> {
  return invoke<Computer>("computer").catch(() => null);
}

// The limits last asked for and the saves on their way, for each hive (null for
// the defaults) that has one. Another hive can be chosen before a save is done.
const saving = new Map<string | null, { wanted: RelayLimits; saves: number }>();

/// Whether a save is on its way: for `hive`, or null for the defaults, or for
/// any of them without it. The lists are left alone meanwhile.
export const savingLimits = (hive?: string | null): boolean =>
  hive === undefined ? saving.size > 0 : saving.has(hive);

/// Save `change` to the limits `saved` of `hive`, or to the defaults without
/// one. A limit that is undefined is no longer chosen. A second change made
/// before the first is saved keeps the first.
export async function saveLimits<State>(
  hive: string | null,
  saved: RelayLimits,
  change: RelayLimits,
): Promise<State> {
  const own = saving.get(hive) ?? { wanted: saved, saves: 0 };
  saving.set(hive, own);
  own.wanted = { ...own.wanted, ...change };
  own.saves++;
  try {
    return await invoke<State>("set_limits", { hive, limits: own.wanted });
  } finally {
    if (--own.saves === 0) saving.delete(hive);
  }
}
