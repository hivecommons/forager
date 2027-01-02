import { toolOf } from "./ai-tool.js";
import { TILES } from "./tool-tiles.js";
import { invoke } from "./commands.js";
import {
  byId,
  checkRules,
  newTool,
  page,
  refreshJoined,
  render,
  renderSetup,
} from "./choose-hive.js";
import type { ForagerState } from "./choose-hive.js";

let supported = false;
let saving = false;
let savedTools: string[] = [];
let draft: { hive: string; tool: string } | null = null;

const label = (tool: string): string => TILES[tool]?.name ?? tool;
const ownRunning = (): boolean =>
  Boolean(
    page.starting ||
    page.state?.starting ||
    (page.state?.relay && page.state.relay.status !== "stopped"),
  );

export const savingHiveTool = (): boolean => saving;

// Whether hivectl can change or remove the tool saved for the chosen hive, so
// that the buttons for it are the ways on.
export const savedToolChangeable = (): boolean => supported && savedTools.length > 0;

export function savedToolDraft(): string | undefined {
  return draft && draft.hive === page.state?.hive?.hive_name ? draft.tool : undefined;
}

// A running named relay need not be stopped to replace the tool on the
// hive's own profile. Keep the pick here until the profile change is confirmed.
export function canPickSavedTool(): boolean {
  return supported && !ownRunning() && savedTools.length > 0;
}

export function pickSavedTool(tool: string): void {
  const hive = page.state?.hive?.hive_name;
  if (!hive) return;
  draft = {
    hive,
    tool: tool || page.state?.defaults?.tool || toolOf(page.state),
  };
  if (savedTools.includes(draft.tool)) draft = null;
  render();
}

export function renderSavedHiveTool(tools: string[]): void {
  savedTools = tools;
  const summary = byId("saved-hive-tool");
  const actions = byId("saved-hive-tool-actions");
  const change = byId<HTMLButtonElement>("replace-saved-hive-tool");
  const remove = byId<HTMLButtonElement>("remove-saved-hive-tool");
  const unknown = tools.filter((tool) => !Object.hasOwn(TILES, tool));
  summary.hidden = unknown.length === 0;
  summary.textContent = unknown.length === 0 ? "" : `Saved for this hive: ${unknown.join(" or ")}.`;
  actions.hidden = !supported || tools.length === 0 || page.state?.setup.consent !== "Ok";
  const chosen = savedToolDraft() ?? toolOf(page.state);
  change.hidden = actions.hidden || tools.includes(chosen);
  // Like the consent button: while these are not on offer, Start stays the
  // card's only primary button, hidden or not.
  change.classList.toggle("btn-primary", !change.hidden);
  if (actions.hidden) return;
  const action = `Use ${label(chosen)} instead`;
  if (change.textContent !== action) change.textContent = action;
  const removal = `Remove ${tools.map(label).join(" or ")}`;
  if (remove.textContent !== removal) remove.textContent = removal;
  change.disabled = remove.disabled = saving || ownRunning();
  const note = byId("saved-hive-tool-note");
  if (ownRunning())
    note.textContent = "Stop the hive's own relay on Status to change or remove its saved AI tool.";
  else if (note.textContent?.startsWith("Stop the hive's own relay")) note.textContent = "";
}

async function changeSavedTool(remove: boolean): Promise<void> {
  const hive = page.state?.hive?.hive_name;
  if (!hive || saving || !supported || ownRunning() || savedTools.length === 0) return;
  const tool = remove ? null : (savedToolDraft() ?? toolOf(page.state));
  if (tool && savedTools.includes(tool)) return;
  const dialog = byId<HTMLDialogElement>("saved-tool-dialog");
  if (dialog.open) return;
  const previous = savedTools.join();
  byId("saved-tool-question").textContent = tool
    ? `Use ${label(tool)} for ${hive}?`
    : `Remove ${savedTools.map(label).join(" or ")} from ${hive}?`;
  byId("saved-tool-detail").textContent = tool
    ? "This clears the saved model and effort. The next start uses the new tool."
    : "This hive will follow your default AI tool in Preferences.";
  byId("saved-tool-confirm").textContent = tool ? "Use instead" : "Remove";
  dialog.returnValue = "";
  const confirmed = new Promise<boolean>((resolve) => {
    dialog.addEventListener("close", () => resolve(dialog.returnValue === "confirm"), {
      once: true,
    });
  });
  dialog.showModal();
  if (
    !(await confirmed) ||
    ownRunning() ||
    page.state?.hive?.hive_name !== hive ||
    savedTools.join() !== previous
  )
    return;

  const note = byId("saved-hive-tool-note");
  saving = true;
  page.rulesRequest++;
  renderSetup();
  let changed = false;
  try {
    await page.choiceSaved;
    page.state = await invoke<ForagerState>("set_saved_hive_tool", { hive, tool });
    draft = null;
    changed = true;
    await refreshJoined();
    note.textContent = tool
      ? `Saved ${label(tool)} for ${hive}.`
      : `${hive} now follows your default AI tool.`;
  } catch (error) {
    note.textContent = `Could not update the saved AI tool: ${error}`;
  } finally {
    saving = false;
    render();
    if (changed) void newTool();
    else void checkRules();
  }
}

export function wireSavedHiveTool(): void {
  byId("replace-saved-hive-tool").addEventListener("click", () => void changeSavedTool(false));
  byId("remove-saved-hive-tool").addEventListener("click", () => void changeSavedTool(true));
  void invoke<boolean>("can_set_saved_hive_tool").then(
    (can) => {
      supported = can;
      renderSetup();
    },
    () => {},
  );
}
