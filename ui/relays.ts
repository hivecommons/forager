// Your relays: the relays of the chosen hive, each with its role, state and
// task, and adding, starting, pausing, stopping and removing the named ones.

import { relayAddress } from "./all-relays.js";
import { copyOf, knownNames, shownName } from "./relay-copies.js";
import {
  ANOTHER_MODEL,
  EFFORT_LEVELS,
  cleanRole,
  modelOptions,
  modelsNote,
  rulesSummary,
  unreadModelText,
  tasksHint,
} from "./hive-choice.js";
import type { JoinedHive, ModelOffer, RulesCheck } from "./hive-choice.js";
import { FIRST_EFFORT } from "./default-model.js";
import { actionLabel, hasTask, relayPageRows } from "./relays-model.js";
import type { RelayAction, RelaysPageState } from "./relays-model.js";
import { takePrefill } from "./relay-prefill.js";
import type { RelayPrefill } from "./relay-prefill.js";
import { takeSaved } from "./saved-news.js";
import { KIND_ICON, sidebarKind, sidebarLabel, sidebarName } from "./simple-view-model.js";
import { startCancelled, startFailure } from "./relay-status.js";
import { slowStartCard } from "./slow-start.js";
import {
  effortInName,
  showModelChoice,
  showTool,
  showToolNote,
  toolInfo,
  toolOf,
} from "./ai-tool.js";
import { invoke, listen } from "./tauri.js";

const byId = <T extends HTMLElement>(id: string): T => {
  const el = document.getElementById(id);
  if (!el) throw new Error(`Missing element: ${id}`);
  return el as T;
};

const showSlowStart = slowStartCard(() => byId("list-heading"));

let state: RelaysPageState | null = null;
// Whether the background service answers: then `state` is what it is doing.
let connected = false;
let joined: JoinedHive[] = [];
const known = (): string[] => knownNames(state?.hive?.hive_name, joined);
// One request at a time: a start takes a while, and the service refuses
// other changes meanwhile. Buttons stay enabled, so none loses the focus.
// While a request runs this is what it does, such as "starting scan".
let busy: string | null = null;
// What the list shows, so it is rebuilt only when that changes.
let shown = "";
// The AI tool picked for the relay to add: Forager's own until another is.
let tool: string | null = null;
// The hive and tool the Model list and the rules under the form are for.
let rulesFor: string | null = null;
// Its answer to a check with no model: what it accepts.
let accepts: RulesCheck | null = null;
// Which of the tool's models Forager offers it accepts; null while it is being
// asked.
let offer: ModelOffer | null = null;
// What the Hives page chose for the form, until the form has it.
let prefill: RelayPrefill | null = null;

const say = (text: string): void => {
  byId("status").textContent = text;
};

const fail = (text: string): void => {
  byId("error").textContent = text;
};

const waitText = (doing: string): string =>
  `Forager is still ${doing}. Try again when that is done.`;

// Whether another request still runs. Then the press that asks does nothing,
// and the page says so, beside the line that says what is running.
function mustWait(): boolean {
  if (busy === null) return false;
  fail(waitText(busy));
  // The line is at the top of the page, and the button may be far below it.
  byId("error").scrollIntoView({ block: "nearest" });
  return true;
}

// What Forager is doing, at the foot of the sidebar, in the words and the shape
// the Status page has for it.
function renderSidebar(): void {
  const now = connected ? state : null;
  const hive = now?.hive?.hive_name ?? "";
  const kind = now ? sidebarKind(now, hasTask(now, hive)) : "disconnected";
  byId("sidebar-status").dataset.kind = kind;
  byId("sidebar-mark").setAttribute("d", KIND_ICON[kind].sidebar);
  byId("sidebar-state").textContent = now ? sidebarLabel(now) : "Not connected";
  byId("sidebar-hive").textContent = now ? sidebarName(now) : "";
}

function renderList(): void {
  if (!state) return;
  const current = state;
  const rows = relayPageRows(current, joined).map((row) => ({
    ...row,
    labels: row.actions.map((action) => actionLabel(action, hasTask(current, row.name))),
  }));
  const next = JSON.stringify([rows, known()]);
  if (next === shown) return;
  shown = next;

  const list = byId("relays");
  const active = document.activeElement;
  const focused = list.contains(active) ? (active as HTMLElement) : null;
  const focusedRow = focused?.closest<HTMLElement>("li")?.dataset.relay;
  const focusedAction = focused?.dataset.action;
  let target: HTMLElement | null = focused ? byId("list-heading") : null;

  list.replaceChildren(
    ...rows.map((row) => {
      const item = document.createElement("li");
      item.className = "row";
      item.dataset.relay = row.name;
      const about = document.createElement("div");
      about.className = "row-text";
      const name = document.createElement("h3");
      name.className = "row-label row-label-strong";
      name.textContent = shownName(row.name, known());
      name.tabIndex = -1;
      const text = document.createElement("p");
      text.className = "row-desc";
      text.textContent = row.text;
      about.append(name, text);
      item.append(about);
      if (row.name === focusedRow) target = name;
      const actions = document.createElement("div");
      actions.className = "actions";
      if (row.signIn) {
        const link = document.createElement("a");
        link.className = "btn btn-primary";
        link.dataset.action = "sign-in";
        link.textContent = "Sign in";
        link.href = `simple-view.html${relayAddress(row.name)}`;
        link.setAttribute("aria-label", `Sign in: ${shownName(row.name, known())}`);
        if (row.name === focusedRow && focusedAction === "sign-in") target = link;
        actions.append(link);
      }
      if (row.own) {
        const note = document.createElement("p");
        note.className = "row-desc";
        note.textContent =
          "The hive's own relay. Start it on the Hives page; pause it or stop it on the Status page.";
        about.append(note);
        if (row.signIn) item.append(actions);
        return item;
      }
      row.actions.forEach((action, i) => {
        const button = document.createElement("button");
        button.type = "button";
        button.className = "btn";
        button.dataset.action = action;
        button.textContent = row.labels[i];
        // The rows have the same buttons: say which relay each one is for.
        button.setAttribute("aria-label", `${row.labels[i]}: ${shownName(row.name, known())}`);
        button.addEventListener("click", () => act(action, row.name));
        if (row.name === focusedRow && action === focusedAction) target = button;
        actions.append(button);
      });
      // A relay that can be stopped runs, so it has a session to look at.
      if (row.actions.includes("stop")) {
        const button = document.createElement("button");
        button.type = "button";
        button.className = "btn";
        button.dataset.action = "session";
        button.textContent = "Open session";
        button.setAttribute("aria-label", `Open session: ${shownName(row.name, known())}`);
        button.addEventListener("click", () => void openSession(row.name));
        if (row.name === focusedRow && focusedAction === "session") target = button;
        actions.append(button);
      }
      const settings = document.createElement("a");
      settings.className = "btn";
      settings.dataset.action = "settings";
      settings.textContent = "Settings";
      settings.href = `relay-settings.html#${encodeURIComponent(copyOf(row.name, known()).relay)}`;
      settings.setAttribute("aria-label", `Settings: ${shownName(row.name, known())}`);
      if (row.name === focusedRow && focusedAction === "settings") target = settings;
      actions.append(settings);
      item.append(actions);
      return item;
    }),
  );
  target?.focus();
}

function render(): void {
  const hive = state?.hive?.hive_name ?? null;
  byId("no-hive").hidden = state === null || hive !== null;
  byId("list-section").hidden = hive === null;
  byId("add-section").hidden = hive === null;
  renderSidebar();
  showSlowStart(state);
  // The card says that a relay starts; "Starting docs…" would say it again.
  if (state?.starting && byId("status").textContent?.startsWith("Starting ")) say("");
  renderList();
  if (hive === null) return;
  const filled = prefill?.hive === hive ? prefill : null;
  prefill = null;
  tool = filled?.tool ?? tool ?? toolOf(state);
  showTool(byId<HTMLSelectElement>("tool"), { tool }, false);
  showToolNote(byId("tool-sign-in"), { ...state, tool });
  const tasks = tasksHint(tool);
  byId("tasks-hint").hidden = tasks === null;
  byId("tasks-hint").textContent = tasks;
  // A hidden list that must be filled in would stop the form without a word.
  byId<HTMLSelectElement>("model").required = showModelChoice(tool);
  if (rulesFor !== `${hive}/${tool}`) void showRules(hive, tool, filled);
  if (filled) showFilled(filled);
}

// Say that the form is filled in, and put the focus on the name, the one thing
// the contributor has not chosen.
function showFilled({ name, role }: RelayPrefill): void {
  const box = byId<HTMLInputElement>("name");
  box.value = name;
  byId<HTMLInputElement>("role").value = role;
  byId("filled-note").hidden = false;
  box.setAttribute("aria-describedby", "filled-note name-hint");
  box.focus();
}

async function refreshJoined(): Promise<void> {
  try {
    joined = await invoke<JoinedHive[]>("joined_hives");
  } catch (err) {
    fail(`Could not read your relays from hivectl: ${err}`);
  }
}

// The model picked in the Model list, or the one typed in the Model name box
// when the list is on "Another model…". "" when there is none yet.
function chosenModel(): string {
  const picked = byId<HTMLSelectElement>("model").value;
  return picked === ANOTHER_MODEL ? byId<HTMLInputElement>("model-name").value.trim() : picked;
}

const chosenTool = (): string => tool ?? toolOf(state);

// The model and effort saved for the hive's own relay, when the relay to add
// runs the same AI tool.
const savedChoice = () => (chosenTool() === toolOf(state) ? state?.relay_model : null);

// The name of an agy model says its effort, so there is none to pick beside it.
function renderEffort(): void {
  const effort = byId<HTMLSelectElement>("effort");
  const named = effortInName(chosenTool(), chosenModel());
  if (named !== null) effort.value = named;
  effort.disabled = named !== null;
  byId("unread-model").textContent = unreadModelText(chosenModel(), chosenTool());
}

// Fill the Model list, show the Model name box when it is asked for, and say
// what the hive accepts. What is picked stays picked. An unchanged list is left
// alone, so it does not close while the contributor has it open.
function renderModels(): void {
  const select = byId<HTMLSelectElement>("model");
  const picked = select.value;
  const kept = [savedChoice()?.model ?? "", picked === ANOTHER_MODEL ? "" : picked];
  const values = ["", ...modelOptions(offer, [accepts], kept, chosenTool()), ANOTHER_MODEL];
  if (values.join("\n") !== Array.from(select.options, (option) => option.value).join("\n")) {
    const text = (value: string) =>
      value === "" ? "Choose a model" : value === ANOTHER_MODEL ? "Another model…" : value;
    select.replaceChildren(
      ...values.map((value) =>
        Object.assign(document.createElement("option"), { value, text: text(value) }),
      ),
    );
    select.value = picked;
  }
  const typed = picked === ANOTHER_MODEL;
  byId("model-name-label").hidden = !typed;
  const box = byId<HTMLInputElement>("model-name");
  box.hidden = !typed;
  // A hidden box that must be filled in would stop the form without a word.
  box.required = typed;

  byId("model-note").textContent = modelsNote(offer, [accepts], chosenTool());
  // Patterns are of use only when Forager has no model of its own to offer.
  const withPatterns = offer !== null && offer.models.length === 0;
  // Without a model to pick, a refusal of the hive is final.
  const refused = toolInfo(chosenTool()).choosesModel && accepts?.can_start === false;
  const summary = accepts ? rulesSummary(accepts, withPatterns, chosenTool()) : "";
  byId("rules").textContent = refused ? (accepts?.why ?? "") : summary;
  renderEffort();
}

// Begin the form with the model and effort saved for the own relay of `hive`,
// or with the ones `filled` in from the Hives page, and ask the hive what it
// accepts and which of Forager's models. What was picked or answered for another
// hive goes.
async function showRules(hive: string, tool: string, filled: RelayPrefill | null): Promise<void> {
  const wanted = `${hive}/${tool}`;
  rulesFor = wanted;
  accepts = null;
  offer = null;
  const select = byId<HTMLSelectElement>("model");
  select.value = "";
  byId<HTMLInputElement>("model-name").value = "";
  // Puts the saved model in the list, whether or not the hive accepts it.
  renderModels();
  const begin = filled ?? savedChoice();
  const model = begin?.model ?? "";
  if (filled?.typed) {
    select.value = ANOTHER_MODEL;
    byId<HTMLInputElement>("model-name").value = model;
  } else {
    select.value = model;
    // The Hives page had it in its list; this one may not have it yet.
    if (select.value !== model) select.append(new Option(model, model, false, true));
  }
  byId<HTMLSelectElement>("effort").value = begin?.effort || "high";
  renderModels();

  const asked = invoke<ModelOffer>("offered_models", { hive, tool })
    // The note under the form says that a model can still be typed.
    .catch(() => ({ models: [], all_answered: false }))
    .then((answer) => {
      if (rulesFor !== wanted) return;
      offer = answer;
      renderModels();
    });
  const answer = await invoke<RulesCheck>("check_hive_rules", {
    hive,
    model: "",
    effort: "",
    tool,
  }).catch(() => null);
  if (rulesFor === wanted) {
    accepts = answer;
    renderModels();
  }
  await asked;
}

// Run one request and show what came of it. Says whether it went through. The
// outcome is said last, when the list shows it and the next press counts.
async function run(
  doing: string,
  done: string,
  failed: string,
  request: () => Promise<RelaysPageState>,
): Promise<boolean> {
  if (mustWait()) return false;
  // "Starting scan…" is "starting scan" inside a sentence.
  const now = doing.charAt(0).toLowerCase() + doing.slice(1).replace("…", "");
  busy = now;
  fail("");
  say(doing);
  let problem: string | null = null;
  try {
    state = await request();
  } catch (err) {
    problem = startFailure(failed, err);
    // A request that failed may have changed the state too.
    state = await invoke<RelaysPageState>("get_state").catch(() => state);
  }
  await refreshJoined();
  busy = null;
  render();
  // A cancelled start is no failure: the news line says it, not the alert.
  const cancelled = problem !== null && startCancelled(problem);
  say(problem === null ? done : cancelled ? problem : "");
  if (problem !== null && !cancelled) fail(problem);
  // What a press was told meanwhile is no longer true.
  else if (byId("error").textContent === waitText(now)) fail("");
  return problem === null;
}

function act(action: RelayAction, relay: string): void {
  if (action === "remove") {
    if (!mustWait()) askRemove(relay);
    return;
  }
  const send = (command: string, args = {}) => invoke<RelaysPageState>(command, { relay, ...args });
  const shown = shownName(relay, known());
  switch (action) {
    case "start":
      void run(`Starting ${shown}…`, `Started ${shown}.`, `Could not start ${shown}`, () =>
        send("start_contributing"),
      );
      break;
    case "pause":
      void run(`Pausing ${shown}…`, `Paused ${shown}.`, `Could not pause ${shown}`, () =>
        send("pause"),
      );
      break;
    case "resume":
      void run(`Resuming ${shown}…`, `Resumed ${shown}.`, `Could not resume ${shown}`, () =>
        send("resume"),
      );
      break;
    case "finish":
      void run(
        `Asking ${shown} to finish…`,
        `${shown} stops when its task is done.`,
        `Could not stop ${shown}`,
        () => send("quit", { finishFirst: true }),
      );
      break;
    case "stop":
      void run(`Stopping ${shown}…`, `Stopped ${shown}.`, `Could not stop ${shown}`, () =>
        send("quit", { finishFirst: false }),
      );
      break;
  }
}

// Open the window with the session of `relay`. It changes nothing, so it need
// not wait for another request.
async function openSession(relay: string): Promise<void> {
  fail("");
  try {
    await invoke("open_session", { relay });
  } catch (err) {
    fail(`Could not open the session of ${shownName(relay, known())}: ${err}`);
  }
}

let removing: string | null = null;

function askRemove(relay: string): void {
  removing = relay;
  byId("remove-what").textContent =
    `Forager forgets ${relay} and its role, model and effort. The hive and your other relays stay. You can add it again later.`;
  byId<HTMLDialogElement>("remove-dialog").showModal();
}

async function add(): Promise<void> {
  const hive = state?.hive?.hive_name;
  if (!hive) return;
  const box = byId<HTMLInputElement>("name");
  const name = box.value.trim();
  const role = cleanRole(byId<HTMLInputElement>("role").value);
  const tool = chosenTool();
  const model = chosenModel();
  const { choosesModel, ownEffort } = toolInfo(tool);
  const picked = ownEffort ? FIRST_EFFORT : byId<HTMLSelectElement>("effort").value;
  const effort = choosesModel ? "" : picked;
  const added = await run(
    `Adding ${name}…`,
    `Added ${name}. Choose Start to run it.`,
    `Could not add ${name}`,
    async () => {
      // hivectl keeps the model with the relay, so one the hive would
      // refuse is not saved.
      const check = await invoke<RulesCheck>("check_hive_rules", { hive, model, effort, tool });
      if (!check.can_start) throw check.why ?? "This hive does not accept this setup.";
      return invoke<RelaysPageState>("add_relay", { name, role, model, effort, tool });
    },
  );
  if (added) {
    box.value = "";
    byId<HTMLInputElement>("role").value = "";
    byId("filled-note").hidden = true;
    box.setAttribute("aria-describedby", "name-hint");
  }
}

document.addEventListener("DOMContentLoaded", async () => {
  prefill = takePrefill();
  const effort = byId<HTMLSelectElement>("effort");
  for (const level of EFFORT_LEVELS)
    effort.append(Object.assign(document.createElement("option"), { value: level, text: level }));
  effort.value = "high";
  byId("model").addEventListener("change", renderModels);
  byId("model-name").addEventListener("change", renderEffort);
  byId("tool").addEventListener("change", () => {
    tool = byId<HTMLSelectElement>("tool").value;
    render();
  });

  byId("add-form").addEventListener("submit", (event) => {
    event.preventDefault();
    void add();
  });
  const dialog = byId<HTMLDialogElement>("remove-dialog");
  byId("remove-cancel").addEventListener("click", () => dialog.close());
  byId("remove-confirm").addEventListener("click", () => {
    dialog.close();
    const name = removing;
    if (name === null) return;
    void run(`Removing ${name}…`, `Removed ${name}.`, `Could not remove ${name}`, () =>
      invoke<RelaysPageState>("remove_relay", { name }),
    );
  });
  // A relay added or removed with hivectl while Forager was in the background.
  window.addEventListener("focus", async () => {
    await refreshJoined();
    render();
  });

  void listen<RelaysPageState>("forager://state", (next) => {
    state = next;
    connected = true;
    render();
  });
  void listen<null>("forager://disconnected", () => {
    connected = false;
    renderSidebar();
  });
  await refreshJoined();
  try {
    state = await invoke<RelaysPageState>("get_state");
    connected = true;
  } catch (err) {
    fail(`Forager's background service is not answering: ${err}`);
  }
  render();
  // Said last, so that a screen reader hears it.
  const saved = takeSaved();
  if (saved !== "") say(saved);
});
