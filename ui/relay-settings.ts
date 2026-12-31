// The settings of one relay, the hive's own or a named one: its model, effort,
// role and limits, saved together for its next start. The address of the page
// names the relay.

import { relayAddress, relayMenu } from "./all-relays.js";
import { effortInName, showModelChoice } from "./ai-tool.js";
import {
  ANOTHER_MODEL,
  EFFORT_LEVELS,
  cleanRole,
  modelOptions,
  modelsNote,
  rulesSummary,
  unreadModelText,
} from "./hive-choice.js";
import type { JoinedHive, ModelOffer, RulesCheck } from "./hive-choice.js";
import { FIRST_EFFORT } from "./default-model.js";
import { fillList, readComputer, showLimit } from "./limits.js";
import type { Computer } from "./limits.js";
import { MAX_COPIES, copiesSum } from "./relay-copies.js";
import { works } from "./relay-status.js";
import { appliesText, noModelText, settingsOf, settingsSavedText } from "./relay-settings-model.js";
import type { RelaySettings, SettingsState } from "./relay-settings-model.js";
import { allRows, relayNames } from "./several-relays.js";
import { keepSaved } from "./saved-news.js";
import { KIND_ICON, sidebarKind, sidebarLabel, sidebarName } from "./simple-view-model.js";
import { invoke, listen } from "./tauri.js";

const byId = <T extends HTMLElement>(id: string): T => {
  const el = document.getElementById(id);
  if (!el) throw new Error(`Missing element: ${id}`);
  return el as T;
};
const model = byId<HTMLSelectElement>("model");
const modelName = byId<HTMLInputElement>("model-name");
const copies = byId<HTMLInputElement>("copies");
const effort = byId<HTMLSelectElement>("effort");
const role = byId<HTMLInputElement>("role");
const memory = byId<HTMLSelectElement>("memory");
const cpus = byId<HTMLSelectElement>("cpus");

let state: SettingsState | null = null;
let joined: JoinedHive[] = [];
// The relay the form is about, with what is saved for it.
let settings: RelaySettings | null = null;
let offer: ModelOffer | null = null;
let accepts: RulesCheck | null = null;
let saving = false;
// Whether the settings could not be read.
let failed = false;
let computer: Computer | null = null;

const showMenu = relayMenu(
  document.querySelector<HTMLElement>('.nav-item[title="Status"]')!,
  "simple-view.html",
);

function named(): string {
  try {
    return decodeURIComponent(window.location.hash.slice(1));
  } catch {
    return "";
  }
}

function renderSidebar(connected: boolean): void {
  const now = connected ? state : null;
  const kind = now ? sidebarKind(now, works(now)) : "disconnected";
  byId("sidebar-status").dataset.kind = kind;
  byId("sidebar-mark").setAttribute("d", KIND_ICON[kind].sidebar);
  byId("sidebar-state").textContent = now ? sidebarLabel(now) : "Not connected";
  byId("sidebar-hive").textContent = now ? sidebarName(now) : "";
  const rows = now ? allRows(now, 0, null, joined) : [];
  showMenu(rows, settings?.name ?? "");
}

// Where the page was opened from: the card of a relay, whose page the address
// names, the relay's own page, Status while it is the only one, or Your relays
// for one that does not run.
function renderBack(): void {
  const from = new URLSearchParams(window.location.search).get("from");
  const running = relayNames(state);
  const name = settings?.name ?? "";
  const [href, words] =
    from === "relays"
      ? ["relays.html", "Your relays"]
      : from === "status"
        ? ["simple-view.html", "Status"]
        : running.includes(name)
          ? [`simple-view.html${relayAddress(name)}`, name]
          : settings === null || settings.own
            ? ["simple-view.html", "Status"]
            : ["relays.html", "Your relays"];
  const back = byId<HTMLAnchorElement>("back");
  back.href = href;
  back.textContent = `Back to ${words}`;
  byId<HTMLAnchorElement>("cancel").href = href;
}

const chosenModel = (): string =>
  model.value === ANOTHER_MODEL ? modelName.value.trim() : model.value;

// The Model list and what goes with it. What is picked stays picked.
function renderModels(): void {
  if (!settings) return;
  const { tool, fallback } = settings;
  const kept = [settings.model.model, model.value === ANOTHER_MODEL ? "" : model.value];
  const entries = modelOptions(offer, [accepts], kept, tool).map((name): [string, string] => [
    name,
    name,
  ]);
  // A named relay has a model already, unless hivectl is too old to say it.
  if (settings.own || settings.model.model === "") entries.unshift(["", noModelText(settings)]);
  fillList(model, [...entries, [ANOTHER_MODEL, "Another model…"]]);
  const typed = model.value === ANOTHER_MODEL;
  byId("model-name-row").hidden = !typed;
  modelName.required = typed;
  // The name of an agy model says its effort. The hive's own relay can have an
  // effort of its own with the default model, and the default effort with its own.
  const levels = EFFORT_LEVELS.map((level): [string, string] => [level, level]);
  if (settings.own) levels.unshift(["", `Default (${fallback?.effort || FIRST_EFFORT})`]);
  fillList(effort, levels);
  const said = effortInName(tool, chosenModel() || (typed ? "" : (fallback?.model ?? "")));
  if (said !== null) effort.value = said;
  else if (effort.disabled) effort.value = settings.model.effort || (settings.own ? "" : "high");
  effort.disabled = said !== null || (!settings.own && model.value === "");
  byId("model-note").textContent = modelsNote(offer, [accepts], tool);
  const used = chosenModel() || (typed ? "" : (fallback?.model ?? ""));
  byId("unread-model").textContent = unreadModelText(used, tool);
  const withPatterns = offer !== null && offer.models.length === 0;
  byId("rules").textContent = accepts ? rulesSummary(accepts, withPatterns, tool) : "";
}

// What the copies need together, for the number and the limit picked now.
function renderSum(): void {
  if (!settings) return;
  const wanted = Math.min(MAX_COPIES, Math.max(1, Math.floor(copies.valueAsNumber) || 1));
  const memoryEach = memory.value === "" ? settings.base.memory_gb : Number(memory.value);
  const free = computer?.free_memory_gb ?? null;
  const { text, tooMany } = copiesSum(wanted, memoryEach, free, settings.copiesNow);
  const sum = byId("copies-sum");
  sum.textContent = text;
  sum.classList.toggle("text-danger", tooMany);
  // The limits are folded away: a number that does not fit unfolds them.
  if (tooMany) byId<HTMLDetailsElement>("advanced").open = true;
}

// Ask the hive what it accepts, and which of the models Forager offers.
async function askHive(hive: string, tool: string): Promise<void> {
  void invoke<ModelOffer>("offered_models", { hive, tool })
    .catch(() => ({ models: [], all_answered: false }))
    .then((answer) => {
      offer = answer;
      renderModels();
    });
  accepts = await invoke<RulesCheck>("check_hive_rules", {
    hive,
    model: "",
    effort: "",
    tool,
  }).catch(() => null);
  renderModels();
}

// Put what is saved in the form.
async function fill(): Promise<void> {
  if (!state) return;
  settings = settingsOf(state, joined, named());
  renderBack();
  renderSidebar(true);
  const none = byId("none");
  none.hidden = settings !== null;
  byId("form").hidden = settings === null;
  if (!settings) {
    none.textContent = state.hive
      ? `${state.hive.hive_name} has no relay with this name.`
      : "Choose a hive first; relays belong to the hive you work for.";
    return;
  }
  const { limits, base } = settings;
  byId("page-title").textContent = `Settings for ${settings.name}`;
  showModelChoice(settings.tool);
  renderModels();
  model.value = settings.model.model;
  effort.value = settings.model.effort || (settings.own ? "" : "high");
  renderModels();
  role.value = settings.role;
  byId("applies").textContent = appliesText(settings.running);
  copies.value = String(settings.copies);
  computer = await readComputer();
  showLimit(memory, "memory_gb", limits.memory_gb, computer, base.memory_gb);
  showLimit(cpus, "cpus", limits.cpus, computer, base.cpus);
  renderSum();
}

// All that the form holds, to see whether it was changed.
const typed = (): string =>
  JSON.stringify([model, modelName, effort, role, copies, memory, cpus].map((box) => box.value));

async function save(): Promise<void> {
  if (!settings || saving) return;
  saving = true;
  byId("error").textContent = "";
  byId("status").textContent = "";
  const sent = typed();
  const limit = (list: HTMLSelectElement) => (list.value === "" ? undefined : Number(list.value));
  // For a tool that chooses its model itself the list is not shown.
  const none = model.closest<HTMLElement>("[data-model-choice]")!.hidden;
  const chosen = none ? "" : chosenModel();
  // An effort that the model's name says is not one of the relay's own.
  const named = settings.model.model === chosen ? settings.model.effort : "";
  const own = effort.disabled ? named : effort.value;
  try {
    state = await invoke<SettingsState>("edit_relay", {
      name: settings.name,
      role: cleanRole(role.value),
      model: chosen,
      effort: settings.own ? (none ? "" : own) : chosen === "" ? "" : effort.value,
      limits: { memory_gb: limit(memory), cpus: limit(cpus) },
      copies: copies.valueAsNumber,
    });
    joined = await invoke<JoinedHive[]>("joined_hives").catch(() => joined);
    settings = settingsOf(state, joined, settings.name) ?? settings;
    const said = settingsSavedText(settings);
    if (typed() === sent) {
      // Back to where the page was opened from, which says it.
      renderBack();
      keepSaved(said);
      window.location.href = byId<HTMLAnchorElement>("back").href;
      return;
    }
    // What was typed meanwhile stays, for the next Save.
    renderSum();
    byId("status").textContent = said;
  } catch (err) {
    byId("error").textContent = `Could not save the settings: ${err}`;
  }
  saving = false;
}

// What another window or the relay itself changed is news for the sidebar. The
// form keeps what is typed in it.
function receive(next: SettingsState): void {
  state = next;
  renderSidebar(true);
  renderBack();
  if (failed) void load();
  if (!settings) return;
  const now = settingsOf(next, joined, settings.name);
  if (!now) return;
  byId("applies").textContent = appliesText(now.running);
  if (settings.copiesNow === now.copiesNow) return;
  settings.copiesNow = now.copiesNow;
  // Copies that started or ended changed how much memory is free.
  void readComputer().then((read) => {
    computer = read;
    renderSum();
  });
}

async function init(): Promise<void> {
  model.addEventListener("change", () => {
    renderModels();
    if (model.value === ANOTHER_MODEL) modelName.focus();
  });
  modelName.addEventListener("input", renderModels);
  copies.addEventListener("input", renderSum);
  memory.addEventListener("change", renderSum);
  byId("form").addEventListener("submit", (event) => {
    event.preventDefault();
    void save();
  });
  await listen<SettingsState>("forager://state", receive);
  await listen("forager://disconnected", () => renderSidebar(false));
  await load();
}

async function load(): Promise<void> {
  failed = false;
  try {
    [state, joined] = await Promise.all([
      invoke<SettingsState>("get_state"),
      invoke<JoinedHive[]>("joined_hives"),
    ]);
  } catch (err) {
    byId("none").hidden = false;
    byId("none").textContent = `Forager could not read the settings: ${err}`;
    if (state === null) renderSidebar(false);
    failed = true;
    return;
  }
  await fill();
  if (settings) await askHive(state.hive!.hive_name, settings.tool);
}

window.addEventListener("hashchange", () => window.location.reload());
void init();
