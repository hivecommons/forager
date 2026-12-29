// The choices of the Hives page, carried to the Add a relay form of Your relays.
// They are carried once: the button on the Hives page keeps them, and Your
// relays takes them.

const KEY = "forager-relay-prefill";

// The longest name a relay takes (`MAX_ROLE_LENGTH` in `settings.rs`, which
// relay names go by too).
const MAX_NAME_LENGTH = 64;

export interface RelayPrefill {
  hive: string;
  name: string;
  role: string;
  tool: string;
  model: string;
  effort: string;
  // The model was typed under "Another model…".
  typed: boolean;
}

export function keepPrefill(prefill: RelayPrefill): void {
  sessionStorage.setItem(KEY, JSON.stringify(prefill));
}

// The only writer is `keepPrefill`, but a malformed value would stop the page
// from starting at all, so a value that does not parse is no prefill.
export function takePrefill(): RelayPrefill | null {
  const text = sessionStorage.getItem(KEY);
  sessionStorage.removeItem(KEY);
  if (text === null) return null;
  try {
    return JSON.parse(text) as RelayPrefill;
  } catch {
    return null;
  }
}

// A name for a relay of `hive` that runs `tool`, in the characters a relay name
// may have, and none of `taken`, the names of the hives and relays.
export function suggestedName(hive: string, tool: string, taken: readonly string[]): string {
  const stem = hive
    .toLowerCase()
    .replace(/[^a-z0-9_-]+/g, "-")
    .replace(/^-+|-+$/g, "");
  const used = new Set(taken.map((name) => name.toLowerCase()));
  for (let number = 1; ; number++) {
    const end = number === 1 ? tool : `${tool}-${number}`;
    const name = stem === "" ? end : `${stem.slice(0, MAX_NAME_LENGTH - end.length - 1)}-${end}`;
    if (!used.has(name)) return name;
  }
}
