// Preferences: the settings that hold from one start to the next. Each one is
// saved as soon as it is changed. When it cannot be saved, its row says why and
// shows the saved value again.

import {
  ANOTHER_MODEL,
  EFFORT_LEVELS,
  cleanRole,
  modelOptions,
  modelSavedText,
  modelsNote,
  reserveOptions,
  reserveSavedText,
  roleSavedText,
  rulesSummary,
} from "./hive-choice.js";
import type { ModelOffer, RulesCheck } from "./hive-choice.js";
import { relayStopped } from "./relay-status.js";
import type { RelayState } from "./relay-status.js";
import { CHECK_LABELS, checksFor, failingChecks } from "./setup-checks.js";
import type { CheckName, SetupChecks } from "./setup-checks.js";
import { KIND_ICON, sidebarKind, sidebarLabel } from "./simple-view-model.js";
import { HIVECTL_LIMITS, limitsSavedText, memoryRoomText, readComputer } from "./limits.js";
import { saveLimits, savingLimits, showLimit } from "./limits.js";
import type { Computer, Limit, RelayLimits } from "./limits.js";
import { effortInName, showTool, toolLock, toolOf } from "./ai-tool.js";
import { invoke, listen } from "./tauri.js";

interface PreferencesState extends RelayState {
  hive: { hub_url: string; hive_name: string } | null;
  // The running task, if there is one. This page only asks whether there is.
  task?: object | null;
  // The share of the usage kept for the contributor, in percent.
  quota_reserve_percent?: number;
  setup?: { consent: unknown };
  // The limits of a relay for every hive without its own.
  default_limits?: RelayLimits;
}

const byId = <T extends HTMLElement>(id: string): T => {
  const el = document.getElementById(id);
  if (!el) throw new Error(`Missing element: ${id}`);
  return el as T;
};

let state: PreferencesState | null = null;
// Whether the background service answers: then `state` is what it is doing.
let connected = false;
// How many saves of each setting are on their way. Its control is left alone
// meanwhile.
const saves = { reserve: 0, choice: 0, role: 0 };
// Counts the choices of a model and effort, so only the last one is saved.
let choiceRequest = 0;
// The hive, and the AI tool, the Model list and the rules are for.
let rulesFor: string | null = null;
let rulesTool = "claude";
// The last answer of the setup checks.
let checks: Pick<SetupChecks, CheckName> | null = null;
// Its answer to a check with no model: what it accepts.
let accepts: RulesCheck | null = null;
// Which of the models Forager offers for that tool it accepts; null while it is
// being asked.
let offer: ModelOffer | null = null;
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
  const kind = now ? sidebarKind(now, Boolean(now.task)) : "disconnected";
  byId("sidebar-status").dataset.kind = kind;
  byId("sidebar-mark").setAttribute("d", KIND_ICON[kind].sidebar);
  byId("sidebar-state").textContent = now ? sidebarLabel(now) : "Not connected";
  byId("sidebar-hive").textContent = now?.hive?.hive_name ?? "";
}

// The chosen AI tool. A running relay keeps its tool.
function renderTool(): void {
  const lock = toolLock(state);
  showTool(byId<HTMLSelectElement>("tool"), state, lock !== null);
  if (lock !== null) say("tool-status", lock);
  else if (byId("tool-status").textContent?.startsWith("To change")) say("tool-status", "");
  const consent = state?.setup?.consent ?? "Ok";
  byId("tool-consent").hidden = state?.hive == null || consent === "Ok";
}

async function saveTool(): Promise<void> {
  const tool = byId<HTMLSelectElement>("tool").value;
  try {
    state = await invoke<PreferencesState>("set_tool", { tool });
    const signIn = "agy needs a Google sign-in, once, in a terminal.";
    say(
      "tool-status",
      tool === "agy" ? `Saved. ${signIn} After Start, the Status page shows how.` : "Saved.",
    );
  } catch (err) {
    say("tool-status", `Could not change the AI tool: ${err}`, true);
  }
  render();
  showChecks();
}

function renderReserve(): void {
  const saved = state?.quota_reserve_percent;
  if (saves.reserve > 0 || saved === undefined) return;
  const box = byId<HTMLSelectElement>("reserve");
  box.disabled = false;
  fill(box, reserveOptions(saved).map(String), (value) => `${value}%`);
  box.value = String(saved);
}

async function saveReserve(): Promise<void> {
  const percent = Number(byId<HTMLSelectElement>("reserve").value);
  saves.reserve++;
  try {
    state = await invoke<PreferencesState>("update_settings", { quotaReservePercent: percent });
    say("reserve-status", reserveSavedText(percent, relayRuns()));
  } catch (err) {
    say("reserve-status", `Could not save what to keep for yourself: ${err}`, true);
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
    state = await saveLimits<PreferencesState>(null, saved, { [limit]: value });
    say(`${id}-status`, limitsSavedText(null, relayRuns()));
  } catch (err) {
    say(`${id}-status`, `Could not save the limit: ${err}`, true);
  }
  render();
}

// Show `model` in the Model list, with the Model name box when it is "Another
// model…", and what the hive says about models.
function showModel(model: string): void {
  const saved = state?.relay_model?.model ?? "";
  const kept = [saved, model === ANOTHER_MODEL ? "" : model];
  const models = modelOptions(offer, [accepts], kept, toolOf(state));
  const select = byId<HTMLSelectElement>("model");
  // Once a model is saved, there is always one.
  fill(select, [...(saved === "" ? [""] : []), ...models, ANOTHER_MODEL], (value) =>
    value === "" ? "Choose a model" : value === ANOTHER_MODEL ? "Another model…" : value,
  );
  select.value = model;
  // A box that goes gives the keyboard focus back to the list.
  if (document.activeElement === byId("model-name") && model !== ANOTHER_MODEL) select.focus();
  byId("model-name-row").hidden = model !== ANOTHER_MODEL;

  byId("model-note").textContent = modelsNote(offer, [accepts], toolOf(state));
  // Patterns are of use only when Forager has no model of its own to offer.
  const withPatterns = offer !== null && offer.models.length === 0;
  byId("rules").textContent = accepts ? rulesSummary(accepts, withPatterns) : "";
  renderEffort(model);
}

// The name of an agy model says its effort, so there is none to pick beside it.
function renderEffort(model: string): void {
  const effort = byId<HTMLSelectElement>("effort");
  const named = effortInName(toolOf(state), model);
  if (named !== null) effort.value = named;
  effort.disabled = named !== null;
}

// The saved model and effort. Without a saved choice the effort picked stays.
function showSavedChoice(): void {
  const saved = state?.relay_model;
  showModel(saved?.model ?? "");
  if (saved) byId<HTMLSelectElement>("effort").value = saved.effort;
}

function renderChoice(): void {
  const picked = byId<HTMLSelectElement>("model").value;
  if (saves.choice > 0 || picked === ANOTHER_MODEL) showModel(picked);
  else showSavedChoice();
}

// Save the model and effort shown, which the service keeps together, once the
// hive has accepted them. What came of it is said in the row of the control
// that was changed, `line`.
async function saveChoice(line: "model-status" | "effort-status"): Promise<void> {
  const hive = state?.hive?.hive_name;
  if (!hive) return;
  const picked = byId<HTMLSelectElement>("model").value;
  const named = picked === ANOTHER_MODEL ? byId<HTMLInputElement>("model-name").value : picked;
  // While a name is still to be typed, an effort is saved with the saved model.
  const model = named.trim() || (state?.relay_model?.model ?? "");
  renderEffort(model);
  const effort = byId<HTMLSelectElement>("effort").value;
  const request = ++choiceRequest;
  say("model-status", "");
  say("effort-status", "");
  if (model === "") return say(line, "Choose a model too. The two are saved together.");

  saves.choice++;
  let text = "";
  let failed = false;
  try {
    const check = await invoke<RulesCheck>("check_hive_rules", { hive, model, effort });
    // A choice made since then is the one to save.
    if (request === choiceRequest) {
      if (!check.can_start) throw check.why ?? "This hive does not accept this setup.";
      state = await invoke<PreferencesState>("set_relay_model", { hive, model, effort });
      const running = relayRuns() ? { choice: state.relay?.model ?? null } : null;
      text = modelSavedText({ model, effort }, running);
    }
  } catch (err) {
    text = `Could not save the model and effort: ${err}`;
    failed = true;
  }
  saves.choice--;
  if (request === choiceRequest) {
    say(line, text, failed);
    showSavedChoice();
  }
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
    state = await invoke<PreferencesState>("set_relay_role", { role });
    say("role-status", roleSavedText(role, relayRuns()));
  } catch (err) {
    say("role-status", `Could not save the role: ${err}`, true);
  }
  saves.role--;
  // Also while the box has the focus, unless something else is typed by now.
  if (box.value === typed) box.value = state?.relay_role ?? "";
  render();
}

// Ask `hive` what it accepts and which of the models Forager offers. What was
// typed, said or answered for another hive or AI tool goes.
function askHive(hive: string | null): void {
  const tool = toolOf(state);
  const current = () => rulesFor === hive && rulesTool === tool;
  rulesFor = hive;
  rulesTool = tool;
  accepts = null;
  offer = null;
  choiceRequest++;
  byId<HTMLInputElement>("model-name").value = "";
  for (const line of ["model-status", "effort-status", "role-status"]) say(line, "");
  showSavedChoice();
  if (hive === null) return;
  void invoke<ModelOffer>("offered_models", { hive })
    // The note in the row says that a model can still be typed.
    .catch(() => ({ models: [], all_answered: false }))
    .then((answer) => {
      if (!current()) return;
      offer = answer;
      renderChoice();
    });
  void invoke<RulesCheck>("check_hive_rules", { hive, model: "", effort: "" })
    .catch(() => null)
    .then((answer) => {
      if (!current()) return;
      accepts = answer;
      renderChoice();
    });
}

function render(): void {
  renderSidebar();
  if (state === null) return;
  const hive = state.hive?.hive_name ?? null;
  byId("no-hive").hidden = hive !== null;
  for (const row of document.querySelectorAll<HTMLElement>("[data-of-hive]"))
    row.hidden = hive === null;
  byId("for-hive").textContent = hive ?? "";
  renderTool();
  if (hive !== rulesFor || toolOf(state) !== rulesTool) askHive(hive);
  renderReserve();
  renderLimits();
  renderChoice();
  renderRole();
}

function receive(next: PreferencesState): void {
  const before = toolOf(state);
  state = next;
  connected = true;
  byId("error").textContent = "";
  render();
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
  const ready = missing.length === 0;
  const all = checksFor(tool).length === 4 ? "All four" : "All three";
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
  effort.value = "high";

  byId("tool").addEventListener("change", () => void saveTool());
  byId("reserve").addEventListener("change", () => void saveReserve());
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
