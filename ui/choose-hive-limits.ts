// What the chosen hive has of its own on the choose-hive screen, and what
// follows the defaults: the memory and CPU limits, and going back to the
// defaults for these, the AI tool, the model and the effort.

import { HIVECTL_LIMITS, limitsSavedText, readComputer } from "./limits.js";
import { saveLimits, savingLimits, showLimit } from "./limits.js";
import type { Computer, Limit, RelayLimits } from "./limits.js";
import { relayStopped } from "./relay-status.js";
import { USES_DEFAULTS } from "./default-model.js";
import { toolLock } from "./ai-tool.js";
import { saveTool } from "./choose-hive-start.js";
import { byId, checkRules, dropAnswer, page, saveChoice, showSavedChoice } from "./choose-hive.js";
import type { ForagerState } from "./choose-hive.js";

const LISTS: Record<Limit, string> = { memory_gb: "memory-limit", cpus: "cpu-limit" };
let computer: Computer | null = null;
// The hive the line under the limits is about.
let saidFor: string | null = null;

const ownLimits = (): boolean =>
  Object.values(page.state?.hive_limits ?? {}).some((value) => value !== undefined);
const ownModel = (): boolean =>
  Boolean(page.state?.hive_model?.model || page.state?.hive_model?.effort);
const ownTool = (): boolean => page.state?.hive_tool !== undefined;

// Say that the hive follows every default, once it has accepted them, while
// there is nothing else to say.
function renderUsesDefaults(): void {
  const line = byId("limits-status");
  const uses =
    Boolean(page.state?.default_model?.model) &&
    !ownLimits() &&
    !ownModel() &&
    !ownTool() &&
    page.rules?.can_start === true;
  if (uses && line.textContent === "") line.textContent = USES_DEFAULTS;
  else if (!uses && line.textContent === USES_DEFAULTS) line.textContent = "";
}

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
  const reset = byId("btn-defaults");
  const focused = document.activeElement === reset;
  reset.hidden = !ownLimits() && !ownModel() && !ownTool();
  if (focused && reset.hidden) byId("memory-limit").focus();
  renderUsesDefaults();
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

// Go back to the defaults for all that the hive has of its own.
async function useDefaults(): Promise<void> {
  const hive = page.state?.hive?.hive_name;
  if (!hive) return;
  let failed = "";
  const giveUpModel = async (): Promise<void> => {
    try {
      await saveChoice({ hive, model: "", effort: "" });
    } catch (err) {
      failed = `Could not save the model and effort: ${err}`;
    }
  };
  // Start waits for the hive's answer about the default model.
  const before = ownModel();
  if (before) dropAnswer();
  // First, so that what the hive has of its own for the default tool goes too.
  // A running relay keeps its tool: the line about the list says so.
  if (ownTool() && toolLock(page.state) === null) {
    // A model is saved for the tool the hive has, so it goes before the tool.
    if (before) await giveUpModel();
    await saveTool("");
  }
  const model = ownModel();
  if (model) dropAnswer();
  if (ownLimits()) page.limitsSaved = save({ memory_gb: undefined, cpus: undefined });
  const line = byId("limits-status");
  if ((await page.limitsSaved) && page.state?.default_model) line.textContent = "";
  if (model) await giveUpModel();
  if (failed) line.textContent = failed;
  if (before || model) {
    page.choiceEdited = false;
    showSavedChoice();
    void checkRules();
  }
  renderLimits();
}

export function watchDefaults(): void {
  for (const [limit, id] of Object.entries(LISTS) as [Limit, string][]) {
    const list = byId<HTMLSelectElement>(id);
    list.addEventListener("change", () => {
      page.limitsSaved = save({ [limit]: list.value === "" ? undefined : Number(list.value) });
    });
  }
  byId("btn-defaults").addEventListener("click", () => void useDefaults());
  void readComputer().then((answer) => {
    computer = answer;
    renderLimits();
  });
}
