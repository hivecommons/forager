// Your relays: the relays of the chosen hive, each with its role, state and
// task, and adding, starting, pausing, stopping and removing the named ones.

import { knownNames, sameName, shownName } from "./relay-copies.js";
import { relayCards } from "./relay-cards-model.js";
import { openCardWork, relayCardList } from "./relay-cards.js";
import type { CardAction, CardHandlers } from "./relay-cards.js";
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
import { hasTask } from "./relays-model.js";
import type { RelaysPageState } from "./relays-model.js";
import { takePrefill } from "./relay-prefill.js";
import type { RelayPrefill } from "./relay-prefill.js";
import { takeSaved } from "./saved-news.js";
import {
  KIND_ICON,
  consentMissing,
  sidebarKind,
  sidebarLabel,
  sidebarName,
} from "./simple-view-model.js";
import { relayStopped, startCancelled, startFailure, works } from "./relay-status.js";
import type { RelaySummary } from "./relay-status.js";
import { stopQuestion } from "./several-relays.js";
import { slowStartCard } from "./slow-start.js";
import {
  effortInName,
  showModelChoice,
  showTool,
  showToolNote,
  toolInfo,
  toolOf,
} from "./ai-tool.js";
import { invoke, listen } from "./commands.js";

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
let stopping: string | null = null;
const known = (): string[] => knownNames(state?.hive?.hive_name, joined);
// One request at a time: a start takes a while, and the service refuses
// other changes meanwhile. Buttons stay enabled, so none loses the focus.
// While a request runs this is what it does, such as "starting scan".
let busy: string | null = null;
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

// A message the page takes back itself once what it says is no longer true:
// the last one it wrote, so another message that took its place stays.
let lastFailed = "";
const fail = (text: string): void => {
  lastFailed = text;
  byId("error").textContent = text;
};

// Take back `text` when it is still what the page says. What it says is no
// longer true: the hive list read again, or the service answering again.
const takeBack = (text: string): void => {
  if (lastFailed === text && byId("error").textContent === text) fail("");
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

// The cards of the relays, the same as on the Status page. An error of one
// relay is on its card only, so the presses that fail say it there, with the
// action that failed, so it goes when the state no longer matches it.
const cardErrors: Record<string, string> = {};
const cardActions: Record<string, CardAction> = {};

const cardHandlers: CardHandlers = {
  act,
  open: (event, work) => void openCardWork(event, work, byId("error")),
  session: (name) => void openSession(name),
  linkName: () => false,
  signInPage: "simple-view.html",
};

const showCards = relayCardList(byId("relays"), cardHandlers);

function renderList(): void {
  if (!state) return;
  clearStaleCardErrors();
  showCards(relayCards(state, joined, 0, true), cardErrors);
  if (stopping !== null) renderStop(stopping);
}

// Whether what a card's error says is still the case. A stop that failed
// while the relay still runs, a start that failed while it still does not
// run: the message stays until the state contradicts it, and goes when what
// it says is no longer true.
function errorStays(name: string, action: CardAction): boolean {
  const hive = state?.hive?.hive_name;
  if (hive === undefined) return false;
  const row: RelaySummary | undefined = sameName(name, hive)
    ? { ...(state as unknown as RelaySummary), name: hive }
    : (state?.relays ?? []).find((row) => sameName(row.name, name));
  const starts = state?.starting?.relay !== undefined && sameName(state.starting.relay, name);
  const runs = row !== undefined && !starts && !relayStopped(row);
  switch (action) {
    case "start":
      return !runs && !starts;
    case "stop":
      return runs;
    case "pause":
      return runs && row?.mode !== "Paused";
    case "resume":
      return row?.mode === "Paused";
    case "remove":
      return (joined.find((each) => sameName(each.name, hive))?.relays ?? []).some((relay) =>
        sameName(relay, name),
      );
  }
}

// Take back the errors of the cards whose cause is gone.
function clearStaleCardErrors(): void {
  for (const [name, action] of Object.entries(cardActions)) {
    if (!errorStays(name, action)) {
      delete cardErrors[name];
      delete cardActions[name];
    }
  }
}

function render(): void {
  const hive = state?.hive?.hive_name ?? null;
  byId("no-hive").hidden = state === null || hive !== null;
  byId("list-section").hidden = hive === null;
  byId("add-section").hidden = hive === null;
  // The heading names the hive, as the approved look has it.
  if (hive !== null) byId("list-heading").textContent = `Relays for ${hive}`;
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

// The message a failed read of the hive list left, taken back once a later
// read succeeds.
let joinedError = "";

// The message the service's silence left, taken back once a state arrives.
let serviceError = "";

async function refreshJoined(): Promise<void> {
  try {
    joined = await invoke<JoinedHive[]>("joined_hives");
    if (joinedError !== "") takeBack(joinedError);
  } catch (err) {
    joinedError = `Could not read your relays from hivectl: ${err}`;
    fail(joinedError);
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
// `card` names the card an error of the request belongs on, and the action
// that failed, so the error goes when the state no longer matches it.
async function run(
  doing: string,
  done: string,
  failed: string,
  request: () => Promise<RelaysPageState>,
  card?: { relay: string; action: CardAction },
): Promise<boolean> {
  if (mustWait()) return false;
  // "Starting scan…" is "starting scan" inside a sentence.
  const now = doing.charAt(0).toLowerCase() + doing.slice(1).replace("…", "");
  busy = now;
  fail("");
  say(doing);
  if (card !== undefined) delete cardErrors[card.relay];
  let problem: string | null = null;
  let cancelled = false;
  try {
    state = await request();
  } catch (err) {
    // A cancelled start is no failure: the news line says it, not the alert.
    cancelled = startCancelled(err);
    problem = startFailure(failed, err);
    // A request that failed may have changed the state too.
    state = await invoke<RelaysPageState>("get_state").catch(() => state);
  }
  await refreshJoined();
  busy = null;
  render();
  say(problem === null ? done : cancelled ? problem : "");
  if (problem !== null && !cancelled) {
    // An error of one relay is on that relay's card only.
    if (card !== undefined) {
      cardErrors[card.relay] = problem;
      cardActions[card.relay] = card.action;
      renderList();
    } else fail(problem);
  }
  // What a press was told meanwhile is no longer true.
  else if (byId("error").textContent === waitText(now)) fail("");
  return problem === null;
}

function act(action: CardAction, relay: string): void {
  if (action === "remove") {
    if (!mustWait()) askRemove(relay);
    return;
  }
  if (action === "stop") {
    if (!mustWait() && renderStop(relay)) {
      stopping = relay;
      byId<HTMLDialogElement>("stop-dialog").showModal();
    }
    return;
  }
  // The service knows the hive's own relay as the one without a name.
  const own = relay === state?.hive?.hive_name;
  const send = (command: string, args = {}) =>
    invoke<RelaysPageState>(command, { ...(own ? {} : { relay }), ...args });
  const shown = shownName(relay, known());
  switch (action) {
    case "start":
      // Nothing starts before the consent: Start leads to it instead, as the
      // Status page does, rather than to the service's refusal.
      if (state !== null && consentMissing(state)) {
        window.location.href = "consent.html";
        return;
      }
      void run(
        `Starting ${shown}…`,
        `Started ${shown}.`,
        `Could not start ${shown}`,
        () => send("start_contributing"),
        { relay, action },
      );
      break;
    case "pause":
      void run(
        `Pausing ${shown}…`,
        `Paused ${shown}.`,
        `Could not pause ${shown}`,
        () => send("pause"),
        { relay, action },
      );
      break;
    case "resume":
      void run(
        `Resuming ${shown}…`,
        `Resumed ${shown}.`,
        `Could not resume ${shown}`,
        () => send("resume"),
        { relay, action },
      );
      break;
  }
}

function renderStop(name: string): boolean {
  const row =
    state?.relays?.find((row) => row.name === name) ??
    (name === state?.hive?.hive_name ? state : null);
  if (!row || relayStopped(row)) {
    byId<HTMLDialogElement>("stop-dialog").close();
    return false;
  }
  const busy = works(row);
  const words = stopQuestion(name, Number(busy), false, known());
  byId("stop-heading").textContent = words.heading;
  byId("stop-what").textContent = words.what;
  byId("stop-task-note").textContent = words.note;
  byId("stop-finish").textContent = words.finish;
  byId("stop-hand-back").textContent = words.handBack;
  byId("stop-task-note").hidden = !busy;
  byId("stop-finish").hidden = !busy;
  byId("stop-hand-back").hidden = !busy;
  byId("stop-now").hidden = busy;
  return true;
}

function stopRelay(relay: string, finishFirst: boolean): void {
  const shown = shownName(relay, known());
  void run(
    finishFirst ? `Asking ${shown} to finish…` : `Stopping ${shown}…`,
    finishFirst ? `${shown} stops when its task is done.` : `Stopped ${shown}.`,
    `Could not stop ${shown}`,
    () => invoke<RelaysPageState>("quit", { relay, finishFirst }),
    { relay, action: "stop" },
  );
}

// Open the window with the session of `relay`. It changes nothing, so it need
// not wait for another request. The hive's own relay has no name to the
// service, like everywhere else.
async function openSession(relay: string): Promise<void> {
  fail("");
  const own = relay === state?.hive?.hive_name;
  try {
    await invoke("open_session", own ? {} : { relay });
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
  const stopDialog = byId<HTMLDialogElement>("stop-dialog");
  byId("stop-cancel").addEventListener("click", () => stopDialog.close());
  stopDialog.addEventListener("close", () => {
    const trigger = [...byId("relays").querySelectorAll<HTMLElement>("[data-relay]")]
      .find((card) => card.dataset.relay === stopping)
      ?.querySelector<HTMLElement>('[data-control="stop"]');
    stopping = null;
    if (document.activeElement === document.body) (trigger ?? byId("list-heading")).focus();
  });
  for (const id of ["stop-finish", "stop-hand-back", "stop-now"]) {
    byId(id).addEventListener("click", () => {
      const relay = stopping;
      stopDialog.close();
      if (relay !== null) stopRelay(relay, id === "stop-finish");
    });
  }

  const dialog = byId<HTMLDialogElement>("remove-dialog");
  byId("remove-cancel").addEventListener("click", () => dialog.close());
  byId("remove-confirm").addEventListener("click", () => {
    dialog.close();
    const name = removing;
    if (name === null) return;
    void run(
      `Removing ${name}…`,
      `Removed ${name}.`,
      `Could not remove ${name}`,
      () => invoke<RelaysPageState>("remove_relay", { name }),
      { relay: name, action: "remove" },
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
    // A state that arrived answers the message that the service did not.
    if (serviceError !== "") takeBack(serviceError);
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
    serviceError = `Forager's background service is not answering: ${err}`;
    fail(serviceError);
  }
  render();
  // Said last, so that a screen reader hears it.
  const saved = takeSaved();
  if (saved !== "") say(saved);
});
