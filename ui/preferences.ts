// Preferences: the settings that hold from one start to the next. Each one is
// saved as soon as it is changed. When it cannot be saved, its row says why and
// shows the saved value again.

import {
  ANOTHER_MODEL,
  EFFORT_LEVELS,
  cleanRole,
  keepChoice,
  modelOptions,
  modelsNote,
  roleSavedText,
} from "./hive-choice.js";
import type { JoinedHive } from "./hive-choice.js";
import { FIRST_EFFORT } from "./default-model.js";
import type { ModelEffort } from "./default-model.js";
import { relayStopped, works } from "./relay-status.js";
import type { RelayState } from "./relay-status.js";
import { CHECK_LABELS, checksFor, claudeFor, failingChecks } from "./setup-checks.js";
import type { CheckName, SetupChecks } from "./setup-checks.js";
import { KIND_ICON, sidebarKind, sidebarLabel, sidebarName } from "./simple-view-model.js";
import { HIVECTL_LIMITS, limitsSavedText, memoryRoomText, readComputer } from "./limits.js";
import { saveLimits, savingLimits, showLimit } from "./limits.js";
import type { Computer, Limit, RelayLimits } from "./limits.js";
import { effortInName, showModelChoice, showTool, showToolNote } from "./ai-tool.js";
import { defaultToolLock, toolInfo, toolOf, withDefaults } from "./ai-tool.js";
import { accessRows, addAccessRows } from "./tool-access.js";
import type { AccessRows } from "./tool-access.js";
import { otherAccess } from "./other-access.js";
import type { OtherAccessState } from "./other-access.js";
import { OF_THE_HIVE } from "./skin.js";
import { inBrowser, invoke, listen } from "./tauri.js";

interface PreferencesState extends RelayState, OtherAccessState {
  hive: { hub_url: string; hive_name: string } | null;
  // The running task, if there is one. This page only asks whether there is.
  task?: object | null;
  // The share of the usage kept for the contributor, in percent.
  quota_reserve_percent?: number;
  // The skin chosen for every hive. None is that of the hive Forager works for.
  skin?: string;
  setup?: { consent: unknown };
  // The model and effort, for the chosen AI tool, and the limits of a relay for
  // every hive without its own.
  default_model?: ModelEffort;
  default_limits?: RelayLimits;
}

const byId = <T extends HTMLElement>(id: string): T => {
  const el = document.getElementById(id);
  if (!el) throw new Error(`Missing element: ${id}`);
  return el as T;
};

// The rows for the address and the API key of the default AI tool, of the one
// the chosen hive has of its own, and of every other one that needs them.
const defaultAccess = accessRows();
const hiveAccess = addAccessRows("hive-");
const others = new Map<string, AccessRows>();
// The AI tool a link to this page is for, and whether the page went to its rows.
const asked = location.hash.slice(1);
let led = asked === "";

let state: PreferencesState | null = null;
// Whether the background service answers: then `state` is what it is doing.
let connected = false;
// How many saves of each setting are on their way. Its control is left alone
// meanwhile.
const saves = { reserve: 0, choice: 0, role: 0, skin: 0 };
// The hive the Role row is for, and the AI tool the Model list is for.
let roleFor: string | null = null;
let modelsFor: string | null = null;
// The models Forager offers for that tool.
let models: string[] = [];
// The last answer of the setup checks.
let checks: Pick<SetupChecks, CheckName> | null = null;
// What hivectl says about each hive, such as the AI tools of its relays.
let hives: JoinedHive[] | null = null;
let checking = false;
// The rows of the default limits, and what this computer has.
const LIMITS: Record<Limit, string> = { memory_gb: "memory-limit", cpus: "cpu-limit" };
let computer: Computer | null = null;

const relayRuns = (): boolean => state !== null && state.relay !== null && !relayStopped(state);

// Say in a row what came of a change.
function say(id: string, text: string, failed = false): void {
  byId(id).classList.toggle("text-danger", failed);
  byId(id).textContent = text;
}

// Fill `select` with `values`. An unchanged list is left alone, so it does not
// close while the contributor has it open.
function fill(select: HTMLSelectElement, values: string[], text: (value: string) => string): void {
  if (values.join("\n") === Array.from(select.options, (option) => option.value).join("\n")) return;
  select.replaceChildren(
    ...values.map((value) =>
      Object.assign(document.createElement("option"), { value, text: text(value) }),
    ),
  );
}

// What Forager is doing, at the foot of the sidebar, in the words and the shape
// the Status page has for it.
function renderSidebar(): void {
  const now = connected ? state : null;
  const kind = now ? sidebarKind(now, works(now)) : "disconnected";
  byId("sidebar-status").dataset.kind = kind;
  byId("sidebar-mark").setAttribute("d", KIND_ICON[kind].sidebar);
  byId("sidebar-state").textContent = now ? sidebarLabel(now) : "Not connected";
  byId("sidebar-hive").textContent = now ? sidebarName(now) : "";
}

// The chosen AI tool. A running relay keeps its tool.
function renderTool(): void {
  const lock = defaultToolLock(state);
  showTool(byId<HTMLSelectElement>("tool"), state, lock !== null);
  if (lock !== null) say("tool-status", lock);
  else if (byId("tool-status").textContent?.startsWith("To change")) say("tool-status", "");
  showToolNote(byId("tool-sign-in"), state);
  showModelChoice(toolOf(state));
  byId("tool-sign-in-row").hidden = byId("tool-sign-in").hidden;
  defaultAccess.show(state);
  showHiveAccess();
  showOtherAccess();
  const consent = state?.setup?.consent ?? "Ok";
  byId("tool-consent").hidden = state?.hive == null || consent === "Ok";
}

// What the chosen hive's own AI tool is given. The rows above have it when that
// is the default tool too.
function showHiveAccess(): void {
  const own = state?.hive_tool;
  const other = own !== undefined && own !== toolOf(state);
  const uses = `For the AI tool of the hive ${state?.hive?.hive_name}.`;
  hiveAccess.show(other ? { ...state, tool: own } : null, uses);
}

// What the other AI tools are given: those of the relays added on the Your
// relays page. A set of rows stays while the page is open, also when its key is
// removed, so that the page can say so.
function showOtherAccess(): void {
  if (state === null) return;
  const now = otherAccess(state, hives, asked, [...others.keys()]);
  for (const { tool } of now) {
    if (others.has(tool)) continue;
    const rows = addAccessRows(`${tool}-`);
    rows.connect((next) => receive(next as PreferencesState));
    others.set(tool, rows);
  }
  for (const [tool, rows] of others) {
    const entry = now.find((each) => each.tool === tool);
    rows.show(entry ? { ...state, tool } : null, entry?.uses);
  }
}

// Go to the boxes the link to this page is for.
function leadToAsked(): void {
  if (led || state === null) return;
  led = true;
  const rows =
    asked === toolOf(state)
      ? defaultAccess
      : asked === state.hive_tool
        ? hiveAccess
        : others.get(asked);
  if (toolInfo(asked).access) rows?.lead();
}

async function askHives(): Promise<void> {
  hives = await invoke<JoinedHive[]>("joined_hives").catch(() => hives);
  showOtherAccess();
}

async function saveTool(): Promise<void> {
  const tool = byId<HTMLSelectElement>("tool").value;
  try {
    state = withDefaults(await invoke<PreferencesState>("set_tool", { tool }));
    say("tool-status", "Saved.");
  } catch (err) {
    say("tool-status", `Could not change the AI tool: ${err}`, true);
  }
  render();
  showChecks();
}

// The skin is put on by ui/wear-skin.ts, as in every open tab.

function renderSkin(): void {
  byId("appearance").hidden = !inBrowser();
  if (saves.skin > 0 || state === null) return;
  const box = byId<HTMLSelectElement>("skin");
  box.value = state.skin ?? OF_THE_HIVE;
  box.disabled = false;
}

async function saveSkin(): Promise<void> {
  saves.skin++;
  try {
    const { value } = byId<HTMLSelectElement>("skin");
    receive(await invoke<PreferencesState>("update_settings", { skin: value }));
    say("skin-status", "Saved.");
  } catch (err) {
    say("skin-status", `Could not change the skin: ${err}`, true);
  }
  saves.skin--;
  renderSkin();
}

function renderReserve(): void {
  const keep = keepChoice(state);
  if (saves.reserve > 0 || keep === null) return;
  const box = byId<HTMLSelectElement>("reserve");
  box.disabled = false;
  // What was said about the other choice went with it.
  if (byId("reserve-label").textContent !== keep.label) say("reserve-status", "");
  byId("reserve-label").textContent = keep.label;
  byId("reserve-desc").textContent = keep.hint;
  fill(box, keep.values.map(String), (value) => keep.text(Number(value)));
  box.value = String(keep.saved);
}

async function saveReserve(): Promise<void> {
  const keep = keepChoice(state);
  if (keep === null) return;
  const value = Number(byId<HTMLSelectElement>("reserve").value);
  saves.reserve++;
  try {
    state = withDefaults(await invoke<PreferencesState>(...keep.save(value)));
    say("reserve-status", keep.savedText(value, relayRuns()));
  } catch (err) {
    say("reserve-status", `${keep.failed}: ${err}`, true);
  }
  saves.reserve--;
  render();
}

function renderLimits(): void {
  const saved = state?.default_limits;
  if (savingLimits() || saved === undefined) return;
  for (const [limit, id] of Object.entries(LIMITS) as [Limit, string][]) {
    const list = byId<HTMLSelectElement>(id);
    list.disabled = false;
    showLimit(list, limit, saved[limit] ?? HIVECTL_LIMITS[limit], computer);
  }
}

async function saveLimit(limit: Limit): Promise<void> {
  const id = LIMITS[limit];
  const value = Number(byId<HTMLSelectElement>(id).value);
  try {
    const saved = state?.default_limits ?? {};
    state = withDefaults(await saveLimits<PreferencesState>(null, saved, { [limit]: value }));
    say(`${id}-status`, limitsSavedText(null, relayRuns()));
  } catch (err) {
    say(`${id}-status`, `Could not save the limit: ${err}`, true);
  }
  render();
}

// Show `model` in the Model list, with the Model name box when it is "Another
// model…".
function showModel(model: string): void {
  const saved = state?.default_model?.model ?? "";
  const kept = [saved, model === ANOTHER_MODEL ? "" : model];
  const offered = modelOptions({ models, all_answered: true }, [], kept, toolOf(state));
  const select = byId<HTMLSelectElement>("model");
  select.disabled = state?.default_model === undefined;
  // Once a model is saved, there is always one.
  fill(select, [...(saved === "" ? [""] : []), ...offered, ANOTHER_MODEL], (value) =>
    value === "" ? "Choose a model" : value === ANOTHER_MODEL ? "Another model…" : value,
  );
  select.value = model;
  // The names on a server of one's own are not in the list.
  const ownServer = toolInfo(toolOf(state)).access?.address === true;
  byId("model-note").textContent = ownServer ? modelsNote(null, [], toolOf(state)) : "";
  // A box that goes gives the keyboard focus back to the list.
  if (document.activeElement === byId("model-name") && model !== ANOTHER_MODEL) select.focus();
  byId("model-name-row").hidden = model !== ANOTHER_MODEL;
  renderEffort(model);
}

// The name of an agy model says its effort, so there is none to pick beside it.
function renderEffort(model: string): void {
  const effort = byId<HTMLSelectElement>("effort");
  const named = effortInName(toolOf(state), model);
  if (named !== null) effort.value = named;
  effort.disabled = named !== null || state?.default_model === undefined;
}

// The saved default model and effort.
function renderChoice(): void {
  const picked = byId<HTMLSelectElement>("model").value;
  if (saves.choice > 0) return;
  byId<HTMLSelectElement>("effort").value = state?.default_model?.effort || FIRST_EFFORT;
  showModel(picked === ANOTHER_MODEL ? picked : (state?.default_model?.model ?? ""));
}

// Save the model and effort shown as the default, which the service keeps
// together. What came of it is said in the row of the control that was changed,
// `line`.
async function saveChoice(line: "model-status" | "effort-status"): Promise<void> {
  const select = byId<HTMLSelectElement>("model");
  const typed = byId<HTMLInputElement>("model-name").value.trim();
  // While a name is still to be typed, an effort is saved with the saved model.
  const model =
    (select.value === ANOTHER_MODEL ? typed : select.value) || (state?.default_model?.model ?? "");
  if (select.value === ANOTHER_MODEL && typed !== "") showModel(typed);
  renderEffort(model);
  const effort = byId<HTMLSelectElement>("effort").value;
  say("model-status", "");
  say("effort-status", "");
  saves.choice++;
  try {
    state = withDefaults(await invoke<PreferencesState>("set_default_model", { model, effort }));
    say(line, limitsSavedText(null, relayRuns(), "model and effort"));
  } catch (err) {
    say(line, `Could not save the model and effort: ${err}`, true);
  }
  saves.choice--;
  render();
}

function renderRole(): void {
  const box = byId<HTMLInputElement>("role");
  // Left alone while the contributor is typing in it.
  if (saves.role > 0 || document.activeElement === box) return;
  box.value = state?.relay_role ?? "";
}

async function saveRole(): Promise<void> {
  const box = byId<HTMLInputElement>("role");
  const typed = box.value;
  const role = cleanRole(typed);
  saves.role++;
  try {
    state = withDefaults(await invoke<PreferencesState>("set_relay_role", { role }));
    say("role-status", roleSavedText(role, relayRuns()));
  } catch (err) {
    say("role-status", `Could not save the role: ${err}`, true);
  }
  saves.role--;
  // Also while the box has the focus, unless something else is typed by now.
  if (box.value === typed) box.value = state?.relay_role ?? "";
  render();
}

// The models Forager offers for the chosen AI tool. What was typed or said for
// another tool goes.
async function loadModels(): Promise<void> {
  const tool = toolOf(state);
  modelsFor = tool;
  models = [];
  byId<HTMLInputElement>("model-name").value = "";
  byId<HTMLSelectElement>("model").value = "";
  for (const line of ["model-status", "effort-status"]) say(line, "");
  // Without the list a model can still be typed.
  const answer = await invoke<string[]>("tool_models", { tool }).catch(() => []);
  if (modelsFor !== tool) return;
  models = answer;
  renderChoice();
}

function render(): void {
  renderSidebar();
  if (state === null) return;
  const hive = state.hive?.hive_name ?? null;
  byId("no-hive").hidden = hive !== null;
  for (const row of document.querySelectorAll<HTMLElement>("[data-of-hive]"))
    row.hidden = hive === null;
  renderTool();
  if (toolOf(state) !== modelsFor) void loadModels();
  if (hive !== roleFor) say("role-status", "");
  roleFor = hive;
  renderReserve();
  renderSkin();
  renderLimits();
  renderChoice();
  renderRole();
}

function receive(next: PreferencesState): void {
  const before = toolOf(state);
  state = withDefaults(next);
  connected = true;
  byId("error").textContent = "";
  render();
  leadToAsked();
  if (toolOf(state) !== before && !checking) showChecks();
}

// Run the setup checks and say what is missing. The Welcome page is where that
// is fixed, so the button then leads there.
async function runChecks(): Promise<void> {
  if (checking) return;
  checking = true;
  say("checks-desc", "Checking…");
  try {
    checks = await invoke<Pick<SetupChecks, CheckName>>("run_setup_checks_cmd");
    if (checks.hivectl === "Ok" && checks.claude_signin !== "Ok") await askHives();
    showChecks();
  } catch (err) {
    say("checks-desc", `Could not complete setup checks: ${err}`, true);
  }
  checking = false;
}

// What the last checks found, for the chosen AI tool.
function showChecks(): void {
  if (checks === null) return;
  const tool = toolOf(state);
  const missing = failingChecks(checks, tool).map((name) => CHECK_LABELS[name]);
  const needed = claudeFor(state, hives);
  if (needed && checks.claude_signin !== "Ok")
    missing.push(`${CHECK_LABELS.claude_signin}, for ${needed.name}`);
  const ready = missing.length === 0;
  const all = checksFor(tool).length + (needed ? 1 : 0) === 4 ? "All four" : "All three";
  say("checks-desc", ready ? `${all} are ready.` : `Not ready: ${missing.join(", ")}.`, !ready);
  const focused = document.activeElement === byId("btn-recheck");
  byId("btn-recheck").hidden = !ready;
  byId("setup-link").hidden = ready;
  if (focused && !ready) byId("setup-link").focus();
}

/// The commit the running app was built from.
interface BuildCommit {
  commit: string;
  modified: boolean;
  committed_at: number | null;
}

// The date is in the form and the time zone the system is set to.
function commitText({ commit, modified, committed_at }: BuildCommit): string {
  const text = `Commit ${commit}${modified ? " with local changes" : ""}`;
  if (committed_at === null) return text;
  const when = new Date(committed_at * 1000).toLocaleString(undefined, {
    year: "numeric",
    month: "long",
    day: "numeric",
    hour: "numeric",
    minute: "2-digit",
    timeZoneName: "short",
  });
  return `${text}, ${when}`;
}

async function showCommit(): Promise<void> {
  try {
    const build = await invoke<BuildCommit | null>("build_commit");
    if (build === null) return;
    byId("commit").textContent = commitText(build);
    byId("commit").hidden = false;
  } catch (err) {
    console.error("Failed to read the commit:", err);
  }
}

async function showVersion(): Promise<void> {
  try {
    byId("version").textContent = `Version ${await invoke<string>("plugin:app|version")}`;
    byId("about").hidden = false;
  } catch (err) {
    console.error("Failed to read the version:", err);
  }
}

document.addEventListener("DOMContentLoaded", async () => {
  const effort = byId<HTMLSelectElement>("effort");
  fill(effort, [...EFFORT_LEVELS], (level) => level);
  effort.value = FIRST_EFFORT;

  byId("tool").addEventListener("change", () => void saveTool());
  for (const rows of [defaultAccess, hiveAccess])
    rows.connect((next) => receive(next as PreferencesState));
  byId("reserve").addEventListener("change", () => void saveReserve());
  byId("skin").addEventListener("change", () => void saveSkin());
  for (const [limit, id] of Object.entries(LIMITS) as [Limit, string][])
    byId(id).addEventListener("change", () => void saveLimit(limit));
  byId("model").addEventListener("change", () => {
    // "Another model…" is saved once its name is typed.
    if (byId<HTMLSelectElement>("model").value === ANOTHER_MODEL) showModel(ANOTHER_MODEL);
    else void saveChoice("model-status");
  });
  byId("model-name").addEventListener("change", () => void saveChoice("model-status"));
  effort.addEventListener("change", () => void saveChoice("effort-status"));
  byId("role").addEventListener("change", () => void saveRole());
  byId("btn-recheck").addEventListener("click", () => void runChecks());
  byId("btn-permissions").addEventListener("click", async () => {
    byId("error").textContent = "";
    try {
      await invoke("open_permissions");
    } catch (err) {
      byId("error").textContent = `Could not open the Permissions window: ${err}`;
    }
  });

  void askHives();
  void runChecks();
  void showVersion();
  void showCommit();
  void readComputer().then((answer) => {
    computer = answer;
    byId("memory-room").textContent = memoryRoomText(answer);
    renderLimits();
  });
  void listen<PreferencesState>("forager://state", receive);
  void listen<null>("forager://disconnected", () => {
    connected = false;
    renderSidebar();
  });
  try {
    const now = await invoke<PreferencesState>("get_state");
    if (state === null) receive(now);
  } catch (err) {
    if (state !== null) return;
    byId("error").textContent = `Forager's background service is not answering: ${err}`;
    renderSidebar();
  }
});
