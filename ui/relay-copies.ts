// Copies of a relay: one saved relay that runs several times at once. Kept free
// of the DOM for tests.

/// The most copies hivectl runs.
export const MAX_COPIES = 32;

/// The relay `name` is, or is a copy of, and which copy it is. hivectl names
/// the copies of "docs" "docs.2", "docs.3" and so on, and no relay Forager
/// saves has a "." in its name.
export function copyOf(name: string): { relay: string; number: number } {
  const [, relay, digits] = /^(.+)\.([1-9]\d?)$/.exec(name) ?? [];
  const number = Number(digits);
  return relay !== undefined && number > 1 && number <= MAX_COPIES
    ? { relay, number }
    : { relay: name, number: 1 };
}

/// The name of a relay for people: "docs 2" for the second copy of "docs".
export function shownName(name: string): string {
  const { relay, number } = copyOf(name);
  return number === 1 ? name : `${relay} ${number}`;
}

/// `rows` with each copy behind its relay, in the order of their numbers.
export function withCopies<T extends { name: string }>(rows: T[]): T[] {
  const relays = [...new Set(rows.map((row) => copyOf(row.name).relay))];
  const place = (row: T) => relays.indexOf(copyOf(row.name).relay) * 100 + copyOf(row.name).number;
  return [...rows].sort((a, b) => place(a) - place(b));
}

/// What `copies` of a relay need together, and whether they fit. `free` is what
/// this computer has left beside the `running` ones; null when not known.
export function copiesSum(
  copies: number,
  memory: number,
  free: number | null,
  running: number,
): { text: string; tooMany: boolean } {
  const which = copies === 1 ? "1 copy" : `${copies} copies`;
  const sum = `${which} × ${memory} GB = ${copies * memory} GB.`;
  if (free === null) return { text: sum, tooMany: false };
  const fit = Math.min(running, copies) + Math.floor(free / memory);
  const room = `${sum} This computer has room for ${free} GB${running > 0 ? " more" : ""}.`;
  return copies > fit
    ? { text: `${room} Only ${fit} would ${running > 0 ? "run" : "start"}.`, tooMany: true }
    : { text: room, tooMany: false };
}
