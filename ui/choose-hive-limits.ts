// The memory and CPU limits on the choose-hive screen: the chosen hive's own,
// or the defaults it follows.

import { HIVECTL_LIMITS, limitsSavedText, readComputer } from "./limits.js";
import { saveLimits, savingLimits, showLimit } from "./limits.js";
import type { Computer, Limit, RelayLimits } from "./limits.js";
import { relayStopped } from "./relay-status.js";
import { byId, page } from "./choose-hive.js";
import type { ForagerState } from "./choose-hive.js";

const LISTS: Record<Limit, string> = { memory_gb: "memory-limit", cpus: "cpu-limit" };
let computer: Computer | null = null;
// The hive the line under the limits is about.
let saidFor: string | null = null;

export function renderLimits(): void {
  const hive = page.state?.hive?.hive_name ?? null;
  if (hive !== saidFor) byId("limits-status").textContent = "";
  saidFor = hive;
  if (savingLimits(hive)) return;
  const defaults = page.state?.default_limits;
  const own = page.state?.hive_limits ?? {};
  for (const [limit, id] of Object.entries(LISTS) as [Limit, string][]) {
    const list = byId<HTMLSelectElement>(id);
    list.disabled = defaults === undefined;
    showLimit(list, limit, own[limit], computer, defaults?.[limit] ?? HIVECTL_LIMITS[limit]);
    byId(`${id}-own`).hidden = own[limit] === undefined;
  }
  const reset = byId("btn-default-limits");
  const focused = document.activeElement === reset;
  reset.hidden = Object.values(own).every((value) => value === undefined);
  if (focused && reset.hidden) byId("memory-limit").focus();
}

// Save a change to the chosen hive's own limits. Says whether it is saved: if
// not, the lists go back and the line under them says why.
async function save(change: RelayLimits): Promise<boolean> {
  const hive = page.state?.hive?.hive_name;
  if (!hive) return true;
  let text: string;
  let saved = true;
  try {
    const own = page.state?.hive_limits ?? {};
    const answer = await saveLimits<ForagerState>(hive, own, change);
    page.state = answer;
    text = limitsSavedText(hive, answer.relay !== null && !relayStopped(answer));
  } catch (err) {
    text = `Could not save the limits: ${err}`;
    saved = false;
  }
  renderLimits();
  byId("limits-status").textContent = text;
  return saved;
}

export function watchLimits(): void {
  for (const [limit, id] of Object.entries(LISTS) as [Limit, string][]) {
    const list = byId<HTMLSelectElement>(id);
    list.addEventListener("change", () => {
      page.limitsSaved = save({ [limit]: list.value === "" ? undefined : Number(list.value) });
    });
  }
  byId("btn-default-limits").addEventListener("click", () => {
    page.limitsSaved = save({ memory_gb: undefined, cpus: undefined });
  });
  void readComputer().then((answer) => {
    computer = answer;
    renderLimits();
  });
}
