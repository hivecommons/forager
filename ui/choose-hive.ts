// Choose-hive screen: the hub's hives, joining through hivectl, and the
// chosen hive's rules set against the contributor's model and effort.

import {
  ANOTHER_MODEL,
  EFFORT_LEVELS,
  accessNote,
  canJoin,
  chosenHives,
  cleanRole,
  describeHive,
  hiveTitle,
  hubOrigin,
  joinAddress,
  joinFailureText,
  latestOnly,
  markJoined,
  modelOptions,
  modelsNote,
  openWorkText,
  reserveOptions,
  reserveSavedText,
  roleSavedText,
  rulesSummary,
  startBlockedReason,
  STALE,
} from "./hive-choice.js";
import type { CheckResult, HubHive, JoinedHive, ModelOffer, RulesCheck } from "./hive-choice.js";
import { failureText, relayStatusLines, startFailure } from "./relay-status.js";
import type { RelayState } from "./relay-status.js";
import { relayStopped } from "./relay-status.js";
import { slowStartCard } from "./slow-start.js";
import { modelKeptText } from "./hive-choice.js";
import { KIND_ICON, sidebarKind, sidebarLabel } from "./simple-view-model.js";
import type { StatusKind } from "./simple-view-model.js";
import { effortInName, showTool, toolLock, toolOf } from "./ai-tool.js";
import { channel, invoke, listen } from "./tauri.js";
import { keepInPlace } from "./keep-in-place.js";

interface ForagerState extends RelayState {
  hive: { hub_url: string; hive_name: string } | null;
  // The running task, if there is one. This page only asks whether there is.
  task?: object | null;
  setup: { consent: CheckResult };
  // The share of the usage kept for the contributor, in percent. The service
  // sends it whether or not a relay runs.
  quota_reserve_percent?: number;
}

const byId = <T extends HTMLElement>(id: string): T => {
  const el = document.getElementById(id);
  if (!el) throw new Error(`Missing element: ${id}`);
  return el as T;
};

let state: ForagerState | null = null;
// `again` is there when the hive could not be asked: whether it can be asked
// again, or is being asked again.
type Answer = RulesCheck & { again?: "ready" | "asking" };
let rules: Answer | null = null;
// The chosen hive's answer to a check with no model: what it accepts. Shown
// while there is no answer for a typed model.
let accepts: RulesCheck | null = null;
// Which of the models Forager offers for the chosen AI tool the hive accepts;
// null while it is being asked. `offerFor` is that hive and tool.
let offer: ModelOffer | null = null;
let offerFor: string | null = null;
// Whether the hive is being asked again, because `offer` is not complete.
let offerAgain = false;
// Counts those questions, so the answer to an earlier one is dropped.
let offerRequest = 0;
// The hive, model and effort the answer in `rules` is for: what Start saves
// for the hive's relay.
let checked: { hive: string; model: string; effort: string } | null = null;
// Whether a model was picked or typed or an effort picked in this visit. From
// then on a saved choice no longer replaces what is shown.
let choiceEdited = false;
// Replaced as a whole by each list that is loaded.
let hubHives: HubHive[] = [];
let joined: JoinedHive[] = [];
// What the box of each list says while the list has no hive in it.
const LOADING = "Loading hives…";
let hubNote = LOADING;
let joinedNote = LOADING;
// Counts rules checks, so an answer for an earlier model or effort is dropped.
let rulesRequest = 0;
// The last save of the share to keep: whether it was made.
let reserveSaved = Promise.resolve(true);
// How many saves of the share to keep are on their way.
let reserveSaves = 0;
// Whether a start is on its way: Start was pressed and has no answer yet.
let starting = false;
const showSlowStart = slowStartCard(() => byId("btn-start"));
// An answer for a hub that has since been replaced by another load is dropped.
const listHubHives = latestOnly((hub: string) => invoke<HubHive[]>("list_hub_hives", { hub }));

// Put the status line and the relay line after `id`: the hub form at the top
// of the page, or the Start button once it is pressed, so that what Start did
// is said where the contributor is looking.
function showNewsAfter(id: "hub-form" | "btn-start"): void {
  const status = byId("status");
  if (byId(id).nextElementSibling !== status) byId(id).after(status, byId("relay-status"));
  // The lines are back in the room keepStartInPlace kept for them.
  if (id === "hub-form") byId(id).style.paddingBottom = "";
}

// Say something in the status line. What Start did stays there until another
// control is used: a list of hives that arrives late does not replace it.
function say(text: string): void {
  if (byId("btn-start").nextElementSibling === byId("status")) return;
  byId("status").textContent = text;
}

// The foot of the sidebar: the state in words, colour and shape, and the hive.
function showInSidebar(kind: StatusKind, label: string, hive: string): void {
  byId("sidebar-status").dataset.kind = kind;
  byId("sidebar-mark").setAttribute("d", KIND_ICON[kind].sidebar);
  byId("sidebar-state").textContent = label;
  byId("sidebar-hive").textContent = hive;
}

function renderSidebar(): void {
  if (state === null) return showInSidebar("disconnected", "Not connected", "");
  const kind = sidebarKind(state, Boolean(state.task));
  showInSidebar(kind, sidebarLabel(state), state.hive?.hive_name ?? "");
}

// Why no task is running, where tasks run, and whether a newer Forager is
// out, as the service reports it.
function renderRelay(): void {
  renderSidebar();
  showSlowStart(state);
  // The card says it, and more.
  if (state?.starting && byId("status").textContent === "Starting…")
    byId("status").textContent = "";
  // While a start is on its way, the reason the last one failed is not news.
  const text = state && !starting ? relayStatusLines(state).join(" ") : "";
  // The same text put in again would be read out again.
  const line = byId("relay-status");
  if (line.textContent !== text) line.textContent = text;
  byId("simple-view-link").hidden = !state?.relay;
  renderModelKept();
}

// Says, before Start is pressed, that a running relay does not take the model
// and effort picked. Shown once the hive has accepted them.
function renderModelKept(): void {
  const relay = state && !relayStopped(state) ? state.relay : null;
  byId("model-status").textContent =
    relay && checked && rules?.can_start ? modelKeptText(checked, relay.model ?? null) : "";
}

// The chosen AI tool, and what choosing it brings.
function renderTool(): void {
  const lock = toolLock(state);
  showTool(byId<HTMLSelectElement>("tool"), state, lock !== null);
  const signIn =
    "agy needs a Google sign-in, once, in a terminal. After Start, the Status page shows how.";
  byId("tool-note").textContent = lock ?? (toolOf(state) === "agy" ? signIn : "");
}

// Save the AI tool picked. The service answers with the consent, the model and
// the effort it has for that tool, and the hive is asked again.
async function saveTool(): Promise<void> {
  const tool = byId<HTMLSelectElement>("tool").value;
  try {
    state = await invoke<ForagerState>("set_tool", { tool });
  } catch (err) {
    renderTool();
    byId("tool-note").textContent = `Could not change the AI tool: ${err}`;
    return;
  }
  renderTool();
  newTool();
}

// What was picked and answered for the other tool goes.
function newTool(): void {
  rulesRequest++;
  rules = null;
  accepts = null;
  checked = null;
  choiceEdited = false;
  byId<HTMLSelectElement>("model").value = "";
  byId<HTMLInputElement>("model-name").value = "";
  void loadOffer();
  showSavedChoice();
  renderRelay();
  void checkRules();
}

// The role saved for the joined hive's relay. Left alone while the
// contributor is typing in the box.
function renderRole(): void {
  const box = byId<HTMLInputElement>("role");
  if (document.activeElement !== box) box.value = state?.relay_role ?? "";
}

// Save the role in the box, if it differs from the saved one. Says whether
// the box and the service now agree, so Start never runs with another role
// than the one shown.
async function saveRole(): Promise<boolean> {
  const role = cleanRole(byId<HTMLInputElement>("role").value);
  if (role === (state?.relay_role ?? null)) return true;
  try {
    state = await invoke<ForagerState>("set_relay_role", { role });
    byId("role-status").textContent = roleSavedText(role, state.relay !== null);
    renderRelay();
    return true;
  } catch (err) {
    byId("role-status").textContent = `Could not save the role: ${err}`;
    return false;
  }
}

// The saved share of the usage to keep. Left alone while a save is on its
// way, and an unchanged list is not filled again, so it does not close while
// the contributor has it open.
function renderReserve(): void {
  if (reserveSaves > 0) return;
  const box = byId<HTMLSelectElement>("reserve");
  const saved = state?.quota_reserve_percent;
  box.disabled = saved === undefined;
  if (saved === undefined) return;
  const values = reserveOptions(saved).map(String);
  if (values.join() !== Array.from(box.options, (option) => option.value).join()) {
    box.replaceChildren(
      ...values.map((value) =>
        Object.assign(document.createElement("option"), { value, text: `${value}%` }),
      ),
    );
  }
  box.value = String(saved);
}

// Save the share picked. When it cannot be saved, the box goes back to the
// saved one and the line under it says why. Says whether it is saved.
async function saveReserve(): Promise<boolean> {
  const percent = Number(byId<HTMLSelectElement>("reserve").value);
  reserveSaves++;
  let text: string;
  let saved = true;
  try {
    state = await invoke<ForagerState>("update_settings", { quotaReservePercent: percent });
    text = reserveSavedText(percent, state.relay !== null && !relayStopped(state));
  } catch (err) {
    text = `Could not save what to keep for yourself: ${err}`;
    saved = false;
  }
  reserveSaves--;
  byId("reserve-status").textContent = text;
  renderReserve();
  renderRelay();
  return saved;
}

// Wait for a save of the share to keep that Start must not overtake. Says
// whether it was made: if not, the line under its box says why.
async function reserveIsSaved(): Promise<boolean> {
  byId<HTMLButtonElement>("btn-start").disabled = true;
  const saved = await reserveSaved;
  renderSetup();
  if (!saved) byId("reserve-status").scrollIntoView({ block: "nearest" });
  return saved;
}

// A hive's open work, and first of all that it is offline.
function workText(hive: HubHive): string {
  const work = openWorkText(hive.open_work);
  return canJoin(hive) ? work : `Offline. ${work}`;
}

function renderHives(): void {
  const list = byId<HTMLUListElement>("hives");
  const active = document.activeElement;
  const focusedRow = list.contains(active) ? active?.closest<HTMLElement>("li") : null;
  const focusedHive = focusedRow?.dataset.hiveKey;
  const focusedAction = active?.getAttribute("data-hive-action");
  let focusTarget = focusedHive ? byId("hives-heading") : null;

  list.replaceChildren();
  const hub = byId<HTMLInputElement>("hub-url").value;
  const chosenOnes = chosenHives(hubHives, state?.hive ?? null, hub);
  for (const [i, hive] of markJoined(hubHives, joined, hub).entries()) {
    const address = joinAddress(hive, hub);
    const item = document.createElement("li");
    item.className = "row hive-row";
    item.dataset.hiveKey = JSON.stringify([hubOrigin(address), hive.name]);
    const title = hiveTitle(hive);
    const name = document.createElement("h3");
    name.className = "row-label row-label-strong";
    name.textContent = title;
    name.tabIndex = -1;
    const description = document.createElement("p");
    // One line; the pointer over it shows the whole text.
    description.className = "row-desc truncate";
    description.textContent = describeHive(hive);
    description.title = describeHive(hive);
    const work = document.createElement("p");
    work.className = "row-meta";
    work.textContent = workText(hive);
    const button = document.createElement("button");
    button.type = "button";
    button.className = "btn";
    button.dataset.hiveAction = "join";
    const chosen = chosenOnes[i];
    button.textContent = chosen
      ? "Chosen"
      : !canJoin(hive)
        ? `${title} is offline`
        : hive.joined
          ? `Work for ${title}`
          : `Join ${title}`;
    button.disabled = chosen || !canJoin(hive);
    button.addEventListener("click", () => join(hub, address, hive.name));
    const restoreFocus = focusedHive === item.dataset.hiveKey;
    if (restoreFocus) focusTarget = focusedAction === "join" && !button.disabled ? button : name;
    const text = document.createElement("div");
    text.className = "row-text";
    text.append(name, description);
    const actions = document.createElement("div");
    actions.className = "hive-actions";
    const note = accessNote(hive);
    if (note !== null) {
      const access = document.createElement("p");
      access.className = "row-desc";
      access.textContent = note;
      const request = document.createElement("button");
      request.type = "button";
      request.className = "btn";
      request.dataset.hiveAction = "request";
      request.textContent = "Request access in the browser";
      request.addEventListener("click", () => openHiveList(hub));
      if (restoreFocus && focusedAction === "request") focusTarget = request;
      text.append(access);
      actions.append(request);
    }
    actions.append(button);
    item.append(text, work, actions);
    list.append(item);
  }
  if (hubHives.length === 0) {
    const item = document.createElement("li");
    item.className = "row";
    item.textContent = hubNote;
    list.append(item);
  }
  focusTarget?.focus();
}

function renderJoined(): void {
  const list = byId<HTMLUListElement>("joined");
  list.replaceChildren();
  for (const hive of joined) {
    const item = document.createElement("li");
    const notes = [
      hive.active ? "asked first" : "",
      hive.disabled ? "taking no new work" : "",
    ].filter(Boolean);
    item.textContent = notes.length > 0 ? `${hive.name} (${notes.join(", ")})` : hive.name;
    list.append(item);
  }
  if (joined.length === 0) {
    const item = document.createElement("li");
    item.textContent = joinedNote;
    list.append(item);
  }
}

// The model picked in the Model list, or the one typed in the Model name box
// when the list is on "Another model…". "" when there is none yet.
function chosenModel(): string {
  const picked = byId<HTMLSelectElement>("model").value;
  return picked === ANOTHER_MODEL ? byId<HTMLInputElement>("model-name").value.trim() : picked;
}

// Fill the Model list and show the Model name box when it is asked for. What
// is picked stays picked. An unchanged list is left alone, so it does not
// close while the contributor has it open.
function renderModels(): void {
  const select = byId<HTMLSelectElement>("model");
  const picked = select.value;
  const kept = [state?.relay_model?.model ?? "", picked === ANOTHER_MODEL ? "" : picked];
  const models = modelOptions(offer, [accepts, rules], kept, toolOf(state));
  const values = ["", ...models, ANOTHER_MODEL];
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
  byId("model-name-field").hidden = !typed;
  renderEffort();
}

// The name of an agy model says its effort, so there is none to pick beside it.
function renderEffort(): void {
  const effort = byId<HTMLSelectElement>("effort");
  const named = effortInName(toolOf(state), chosenModel());
  if (named !== null) effort.value = named;
  effort.disabled = named !== null;
}

// The head of the chosen hive's card. The hub's list has its open work and
// its description; when it is not in the list, the card has its name only.
function renderChosen(name: string): void {
  const chosen = chosenHives(
    hubHives,
    state?.hive ?? null,
    byId<HTMLInputElement>("hub-url").value,
  );
  const hive = hubHives.find((_, i) => chosen[i]);
  byId("chosen-name").textContent = hive ? hiveTitle(hive) : name;
  byId("chosen-work").textContent = hive ? workText(hive) : "";
  byId("chosen-description").textContent = hive ? describeHive(hive) : "";
}

// "Try again" stands beside the reason that the hive could not be asked, and
// keeps the focus while the hive is asked again. When it goes, the focus goes
// to what is next. Without such a reason it stands beside the note that the
// Model list is not complete.
function renderTryAgain(): void {
  const check = byId("btn-check-again");
  const models = byId("btn-models-again");
  const focused = [check, models].includes(document.activeElement as HTMLElement);
  check.hidden = !rules?.again || byId("start-why").textContent !== rules.why;
  check.setAttribute("aria-disabled", String(rules?.again === "asking"));
  // A question asked with the other button does not bring this one.
  const unasked = offerAgain && models.hidden;
  models.hidden = !check.hidden || !offer || offer.all_answered || unasked;
  models.setAttribute("aria-disabled", String(offerAgain));
  if (!focused || !check.hidden || !models.hidden) return;
  const start = byId<HTMLButtonElement>("btn-start");
  (start.disabled ? byId("model") : start).focus();
}

function renderSetup(): void {
  const section = byId("setup");
  const hive = state?.hive?.hive_name ?? null;
  section.hidden = hive === null;
  if (hive === null) return;
  renderChosen(hive);

  const consent = state?.setup.consent ?? { Missing: { fix: "" } };
  byId("consent-status").textContent =
    consent === "Ok"
      ? `You have agreed to let an AI agent work for ${hive} on this computer.`
      : `Before any task for ${hive} runs, read and agree to what Forager will do.`;
  byId("btn-consent").textContent =
    consent === "Ok" ? "Read the statement again" : "Read what Forager will do";
  // Until the contributor has agreed, reading it is the one thing to do.
  byId("btn-consent").classList.toggle("btn-primary", consent !== "Ok");

  renderModels();
  byId("model-note").textContent = modelsNote(
    offerAgain ? null : offer,
    [accepts, rules],
    toolOf(state),
  );
  const shown = rules ?? accepts;
  // Patterns are of use only when Forager has no model of its own to offer.
  const withPatterns = offer !== null && offer.models.length === 0;
  byId("rules").textContent = shown ? rulesSummary(shown, withPatterns) : "";

  // While a start is on its way, Start is unavailable and needs no reason.
  const busy = starting || Boolean(state?.starting);
  const why = busy ? "" : startBlockedReason(hive, consent, rules);
  byId("start-why").textContent = why ?? "";
  byId<HTMLButtonElement>("btn-start").disabled = why !== null;
  renderModelKept();
  renderTryAgain();
}

function render(): void {
  renderHives();
  renderJoined();
  renderSetup();
  renderReserve();
  renderRole();
  renderTool();
}

async function refreshJoined(): Promise<void> {
  try {
    joined = await invoke<JoinedHive[]>("joined_hives");
    joinedNote = "None yet.";
  } catch (err) {
    joinedNote = "Could not read your hives from hivectl.";
    say(`Could not read your hives from hivectl: ${err}`);
  }
}

async function loadHives(): Promise<void> {
  const hub = byId<HTMLInputElement>("hub-url").value;
  say(LOADING);
  if (hubHives.length === 0) {
    hubNote = LOADING;
    renderHives();
  }
  try {
    const answer = await listHubHives(hub);
    if (answer === STALE) return;
    hubHives = answer;
    say(`${hubHives.length} hives on this hub.`);
  } catch (err) {
    hubHives = [];
    say(`Could not list the hub's hives: ${err}`);
  }
  hubNote = "No hives listed yet.";
  render();
  void describeHives();
}

// Look up the descriptions the list came without. Each is put in its row when
// it arrives, and dropped when another list has taken this one's place.
async function describeHives(): Promise<void> {
  const hives = hubHives;
  if (hives.length === 0) return;
  try {
    const found = channel<{ index: number; description: string }>(({ index, description }) => {
      if (hives !== hubHives || hives[index].description === description) return;
      hives[index].description = description;
      showDescription(index);
    });
    await invoke("describe_hives", { hives, found });
  } catch {
    // The rows say the project and the repository instead.
  }
}

// Only the text changes: the row, its buttons and the focus stay.
function showDescription(index: number): void {
  const line = byId("hives").children[index].querySelector<HTMLElement>(".row-desc");
  if (line) line.textContent = line.title = describeHive(hubHives[index]);
  const hub = byId<HTMLInputElement>("hub-url").value;
  const chosen = state?.hive ?? null;
  if (!chosen || !chosenHives(hubHives, chosen, hub)[index]) return;
  // The text in the card can take more lines, or fewer: scroll by as much, so
  // that a control below it stays under the pointer.
  const held = document.querySelector("a:hover, button:hover, input:hover, select:hover");
  const top = () => held?.getBoundingClientRect().top ?? 0;
  const before = top();
  renderChosen(chosen.hive_name);
  window.scrollBy(0, top() - before);
}

async function join(hub: string, address: string, hive: string): Promise<void> {
  showNewsAfter("hub-form");
  byId("rules").hidden = false;
  say(`Joining ${hive}…`);
  try {
    state = await invoke<ForagerState>("join_hive", { hub, address, hive });
    renderSidebar();
    rulesRequest++;
    rules = null;
    accepts = null;
    void loadOffer();
    // A choice saved for this hive is what the rules are checked for below.
    showSavedChoice();
    // What was said about the last hive's role is not about this one's.
    byId("role-status").textContent = "";
    await refreshJoined();
    say(`Joined ${state.hive?.hive_name ?? hive}.`);
    render();
    if (state.setup.consent !== "Ok") {
      window.location.href = "consent.html";
    } else {
      // The model and effort already chosen are checked against the new hive.
      void checkRules();
      // The next step is above the list of hives: bring it onto the screen.
      byId("setup").scrollIntoView();
    }
  } catch (err) {
    say(joinFailureText(hive, err));
  }
}

async function openHiveList(hub: string): Promise<void> {
  showNewsAfter("hub-form");
  try {
    await invoke("open_hive_list", { hub });
    say("Request access on the hub's page, then come back to join once it is approved.");
  } catch (err) {
    say(`Could not open the hub's hive list: ${err}`);
  }
}

// Ask the chosen hive which of the models Forager offers for the chosen AI tool
// it accepts, once for each hive and tool. An answer for a hive or tool that is
// no longer the chosen one is dropped.
async function loadOffer(again = false): Promise<void> {
  const hive = state?.hive?.hive_name ?? null;
  const asked = hive === null ? null : `${hive}/${toolOf(state)}`;
  if (asked === offerFor && !again) return;
  offerAgain = asked === offerFor;
  offerFor = asked;
  if (!offerAgain) offer = null;
  const request = ++offerRequest;
  if (hive === null) return;
  if (offerAgain) renderSetup();
  let answer: ModelOffer;
  try {
    answer = await invoke<ModelOffer>("offered_models", { hive });
  } catch {
    // The note under the boxes says that a model can still be typed.
    answer = { models: [], all_answered: false };
  }
  if (request !== offerRequest) return;
  offerAgain = false;
  // A model the hive accepted stays in the list when the hive fails now.
  if (answer.all_answered || answer.models.length >= (offer?.models.length ?? 0)) offer = answer;
  renderSetup();
}

// Put the model and effort saved for the chosen hive's relay in the Model and
// Effort lists, unless the contributor has typed or picked one in this
// visit. Says whether a list changed, so the caller checks the rules again.
function showSavedChoice(): boolean {
  const saved = state?.relay_model;
  if (!saved || choiceEdited) return false;
  const effort = byId<HTMLSelectElement>("effort");
  if (chosenModel() === saved.model && effort.value === saved.effort) return false;
  // Puts the saved model in the list, whether or not the hive accepts it.
  renderModels();
  byId<HTMLSelectElement>("model").value = saved.model;
  effort.value = saved.effort;
  return true;
}

async function checkRules(): Promise<void> {
  const hive = state?.hive?.hive_name;
  const model = chosenModel();
  renderEffort();
  const effort = byId<HTMLSelectElement>("effort").value;
  // The last answer was for another model or effort: Start waits for this one.
  const request = ++rulesRequest;
  if (rules?.again !== "asking") rules = null;
  renderSetup();
  // With no model typed the hive is still asked: that answer starts nothing,
  // and says what the hive accepts.
  if (!hive) return;
  let answer: Answer;
  try {
    answer = await invoke<RulesCheck>("check_hive_rules", { hive, model, effort });
  } catch (err) {
    answer = {
      can_start: false,
      why: `Could not check the hive's rules: ${err}`,
      accepted_models: [],
      min_effort: null,
      again: "ready",
    };
  }
  if (request !== rulesRequest) return;
  rules = answer;
  checked = { hive, model, effort };
  if (model === "") accepts = answer;
  renderSetup();
}

// Ask the hive again about the models it did not answer for, if there are any.
// A press while it is being asked does nothing.
function askModelsAgain(): void {
  if (offer && !offer.all_answered && !offerAgain) void loadOffer(true);
}

// Ask the hive again what it could not be asked. A press while it is being
// asked does nothing.
function checkAgain(): void {
  if (rules?.again !== "ready") return;
  askModelsAgain();
  rules = { ...rules, why: "Asking the hive again…", again: "asking" };
  void checkRules();
}

// Make a change to the page without moving the Start button in the window:
// the lines that change are partly above it.
function keepStartInPlace(change: () => void): void {
  const top = () => byId("btn-start").getBoundingClientRect().top;
  const before = top();
  change();
  window.scrollBy(0, top() - before);
  // At the top of the page there is nothing left to scroll: the lines that
  // moved from above Start to below it leave their room behind.
  const up = before - top();
  const form = byId("hub-form");
  if (up > 0) form.style.paddingBottom = `${(parseFloat(form.style.paddingBottom) || 0) + up}px`;
}

// Say beside the Start button that the relay did not start. `text` is empty
// when the relay line says why. `focused` is whether Start had the focus when
// it was pressed: it lost it when it was disabled.
function startFailed(text: string, focused: boolean): void {
  starting = false;
  keepStartInPlace(() => {
    // "This hive accepts this setup." would contradict a refusal below it.
    byId("rules").hidden = true;
    renderSetup();
    // Without a hive there is no Start button to say it beside.
    showNewsAfter(byId("setup").hidden ? "hub-form" : "btn-start");
    byId("status").textContent = text;
    renderRelay();
  });
  if (focused && document.activeElement === document.body)
    byId("btn-start").focus({ preventScroll: true });
  byId(text === "" ? "relay-status" : "status").scrollIntoView({ block: "nearest" });
}

async function start(): Promise<void> {
  if (reserveSaves > 0 && !(await reserveIsSaved())) return;
  const button = byId<HTMLButtonElement>("btn-start");
  const focused = document.activeElement === button;
  button.disabled = true;
  starting = true;
  keepStartInPlace(() => {
    showNewsAfter("btn-start");
    renderRelay();
    byId("status").textContent = "Starting…";
  });
  byId("status").scrollIntoView({ block: "nearest" });
  // What the hive's rules were checked for when Start was clicked, whatever
  // is typed into the boxes while the start is on its way.
  const choice = checked;
  // A role typed but not yet saved is saved first; a role that cannot be
  // saved stops the start, and the line under the box says why.
  if (!(await saveRole())) {
    startFailed(
      "Could not start: the role is not saved. The line under its box says why.",
      focused,
    );
    byId("role-status").scrollIntoView({ block: "nearest" });
    return;
  }
  // The checked model and effort are saved for the hive's relay, so the
  // start below gives them to it. A choice that cannot be saved stops the
  // start, and the status line says why.
  if (choice) {
    try {
      await invoke<ForagerState>("set_relay_model", choice);
    } catch (err) {
      const text = failureText(err, state);
      startFailed(text === null ? "" : `Could not save the model and effort: ${text}`, focused);
      return;
    }
  }
  try {
    state = await invoke<ForagerState>("start_contributing");
    byId("status").textContent = "Started.";
    window.location.href = "simple-view.html";
  } catch (err) {
    state = await invoke<ForagerState>("get_state").catch(() => state);
    // A failure the relay line already tells is not told again here.
    const text = failureText(err, state);
    startFailed(text === null ? "" : startFailure("Could not start", text), focused);
  }
}

document.addEventListener("DOMContentLoaded", async () => {
  const effort = byId<HTMLSelectElement>("effort");
  for (const level of EFFORT_LEVELS)
    effort.append(Object.assign(document.createElement("option"), { value: level, text: level }));
  effort.value = "high";

  // A text above Start can change while Start is being pressed.
  keepInPlace(byId("btn-start"), byId("setup"));

  byId("hub-form").addEventListener("submit", (event) => {
    event.preventDefault();
    showNewsAfter("hub-form");
    loadHives();
  });
  byId("btn-consent").addEventListener("click", () => {
    window.location.href = "consent.html";
  });
  byId("btn-start").addEventListener("click", start);
  byId("btn-check-again").addEventListener("click", checkAgain);
  byId("btn-models-again").addEventListener("click", askModelsAgain);
  byId("tool").addEventListener("change", () => void saveTool());
  // The last answer is not about the model being typed: Start waits for one
  // that is.
  const dropAnswer = () => {
    rulesRequest++;
    rules = null;
    renderSetup();
  };
  byId("model").addEventListener("change", () => {
    // "Another model…" with nothing typed yet is no question for a hive that
    // has already said what it accepts.
    const typing = byId<HTMLSelectElement>("model").value === ANOTHER_MODEL;
    if (typing && chosenModel() === "" && accepts !== null) dropAnswer();
    else void checkRules();
  });
  byId("model-name").addEventListener("change", checkRules);
  byId("model-name").addEventListener("input", dropAnswer);
  effort.addEventListener("change", checkRules);
  // A model picked or typed or an effort picked is the contributor's own choice.
  const edited = () => {
    choiceEdited = true;
  };
  byId("model").addEventListener("change", edited);
  byId("model-name").addEventListener("input", edited);
  effort.addEventListener("change", edited);
  byId("role").addEventListener("change", () => void saveRole());
  byId("reserve").addEventListener("change", () => {
    reserveSaved = saveReserve();
  });
  // A change made with hivectl while Forager was in the background.
  window.addEventListener("focus", async () => {
    await refreshJoined();
    render();
  });

  try {
    state = await invoke<ForagerState>("get_state");
  } catch (err) {
    say(`Forager's background service is not answering: ${err}`);
  }
  renderRelay();
  renderReserve();
  renderRole();
  renderTool();
  // A choice saved for a hive chosen earlier is shown and checked. Without
  // one, the hive says what it accepts before a model is typed.
  void loadOffer();
  showSavedChoice();
  void checkRules();
  void listen<ForagerState>("forager://state", (next) => {
    const before = toolOf(state);
    const wasStarting = Boolean(state?.starting);
    state = next;
    // Before the card goes, so that Start can take the focus Cancel had.
    if (wasStarting !== Boolean(state.starting)) renderSetup();
    renderRelay();
    renderReserve();
    renderRole();
    renderTool();
    // Chosen on another page or in another window.
    if (toolOf(state) !== before) return newTool();
    void loadOffer();
    if (showSavedChoice()) void checkRules();
  });
  void listen<null>("forager://disconnected", () =>
    showInSidebar("disconnected", "Not connected", ""),
  );
  byId<HTMLInputElement>("hub-url").value = await invoke<string>("default_hub");
  // Neither list waits for the other.
  void refreshJoined().then(render);
  await loadHives();
});
