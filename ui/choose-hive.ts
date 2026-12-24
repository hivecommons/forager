// Choose-hive screen: the hub's hives, joining through hivectl, and the
// chosen hive's rules set against the contributor's model and effort.

import {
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
  openWorkText,
  reserveOptions,
  reserveSavedText,
  roleSavedText,
  rulesSummary,
  startBlockedReason,
  STALE,
} from "./hive-choice.js";
import type { CheckResult, HubHive, JoinedHive, RulesCheck } from "./hive-choice.js";
import { failureText, relayStatusLines } from "./relay-status.js";
import type { RelayState } from "./relay-status.js";
import { relayStopped } from "./relay-status.js";
import { invoke, listen } from "./tauri.js";
import { keepInPlace } from "./keep-in-place.js";

interface ForagerState extends RelayState {
  hive: { hub_url: string; hive_name: string } | null;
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
let rules: RulesCheck | null = null;
// The chosen hive's answer to a check with no model: what it accepts. Shown
// while there is no answer for a typed model.
let accepts: RulesCheck | null = null;
// The hive, model and effort the answer in `rules` is for: what Start saves
// for the hive's relay.
let checked: { hive: string; model: string; effort: string } | null = null;
// Whether a model was typed or an effort picked in this visit. From then on
// a saved choice no longer replaces what the two boxes show.
let choiceEdited = false;
let hubHives: HubHive[] = [];
let joined: JoinedHive[] = [];
// Counts rules checks, so an answer for an earlier model or effort is dropped.
let rulesRequest = 0;
// The last save of the share to keep: whether it was made.
let reserveSaved = Promise.resolve(true);
// How many saves of the share to keep are on their way.
let reserveSaves = 0;
// An answer for a hub that has since been replaced by another load is dropped.
const listHubHives = latestOnly((hub: string) => invoke<HubHive[]>("list_hub_hives", { hub }));

function say(text: string): void {
  byId("status").textContent = text;
}

// Why no task is running, where tasks run, and whether a newer Forager is
// out, as the service reports it.
function renderRelay(): void {
  byId("relay-status").textContent = state ? relayStatusLines(state).join(" ") : "";
  byId("simple-view-link").hidden = !state?.relay;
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
    item.dataset.hiveKey = JSON.stringify([hubOrigin(address), hive.name]);
    const title = hiveTitle(hive);
    const name = document.createElement("h3");
    name.textContent = title;
    name.tabIndex = -1;
    const description = document.createElement("p");
    description.className = "description";
    description.textContent = describeHive(hive);
    const work = document.createElement("p");
    work.className = "open-work";
    work.textContent = canJoin(hive)
      ? openWorkText(hive.open_work)
      : `Offline. ${openWorkText(hive.open_work)}`;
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
    item.append(name, description, work);
    const note = accessNote(hive);
    if (note !== null) {
      const access = document.createElement("p");
      access.className = "hint";
      access.textContent = note;
      const request = document.createElement("button");
      request.type = "button";
      request.className = "btn";
      request.dataset.hiveAction = "request";
      request.textContent = "Request access in the browser";
      request.addEventListener("click", () => openHiveList(hub));
      if (restoreFocus && focusedAction === "request") focusTarget = request;
      item.append(access, request);
    }
    item.append(button);
    list.append(item);
  }
  if (hubHives.length === 0) {
    const item = document.createElement("li");
    item.textContent = "No hives listed yet.";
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
    item.textContent = "None yet.";
    list.append(item);
  }
}

function renderSetup(): void {
  const section = byId("setup");
  const hive = state?.hive?.hive_name ?? null;
  section.hidden = hive === null;
  if (hive === null) return;

  const consent = state?.setup.consent ?? { Missing: { fix: "" } };
  byId("consent-status").textContent =
    consent === "Ok"
      ? `You have agreed to let an AI agent work for ${hive} on this computer.`
      : `Before any task for ${hive} runs, read and agree to what Forager will do.`;
  byId("btn-consent").textContent =
    consent === "Ok" ? "Read the statement again" : "Read what Forager will do";

  const shown = rules ?? accepts;
  byId("rules").textContent = shown ? rulesSummary(shown) : "";
  const datalist = byId<HTMLDataListElement>("accepted-models");
  const models = shown && !shown.accepted_models_are_patterns ? shown.accepted_models : [];
  datalist.replaceChildren(
    ...models.map((model) => Object.assign(document.createElement("option"), { value: model })),
  );

  const why = startBlockedReason(hive, consent, rules);
  byId("start-why").textContent = why ?? "";
  byId<HTMLButtonElement>("btn-start").disabled = why !== null;
}

function render(): void {
  renderHives();
  renderJoined();
  renderSetup();
  renderReserve();
  renderRole();
}

async function refreshJoined(): Promise<void> {
  try {
    joined = await invoke<JoinedHive[]>("joined_hives");
  } catch (err) {
    say(`Could not read your hives from hivectl: ${err}`);
  }
}

async function loadHives(): Promise<void> {
  const hub = byId<HTMLInputElement>("hub-url").value;
  say("Loading hives…");
  try {
    const answer = await listHubHives(hub);
    if (answer === STALE) return;
    hubHives = answer;
    say(`${hubHives.length} hives on this hub.`);
  } catch (err) {
    hubHives = [];
    say(`Could not list the hub's hives: ${err}`);
  }
  render();
}

async function join(hub: string, address: string, hive: string): Promise<void> {
  say(`Joining ${hive}…`);
  try {
    state = await invoke<ForagerState>("join_hive", { hub, address, hive });
    rulesRequest++;
    rules = null;
    accepts = null;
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
  try {
    await invoke("open_hive_list", { hub });
    say("Request access on the hub's page, then come back to join once it is approved.");
  } catch (err) {
    say(`Could not open the hub's hive list: ${err}`);
  }
}

// Put the model and effort saved for the chosen hive's relay in the Model and
// Effort boxes, unless the contributor has typed or picked one in this
// visit. Says whether a box changed, so the caller checks the rules again.
function showSavedChoice(): boolean {
  const saved = state?.relay_model;
  if (!saved || choiceEdited) return false;
  const model = byId<HTMLInputElement>("model");
  const effort = byId<HTMLSelectElement>("effort");
  if (model.value === saved.model && effort.value === saved.effort) return false;
  model.value = saved.model;
  effort.value = saved.effort;
  return true;
}

async function checkRules(): Promise<void> {
  const hive = state?.hive?.hive_name;
  const model = byId<HTMLInputElement>("model").value.trim();
  const effort = byId<HTMLSelectElement>("effort").value;
  // The last answer was for another model or effort: Start waits for this one.
  const request = ++rulesRequest;
  rules = null;
  renderSetup();
  // With no model typed the hive is still asked: that answer starts nothing,
  // and says what the hive accepts.
  if (!hive) return;
  let answer: RulesCheck;
  try {
    answer = await invoke<RulesCheck>("check_hive_rules", { hive, model, effort });
  } catch (err) {
    answer = {
      can_start: false,
      why: `Could not check the hive's rules: ${err}`,
      accepted_models: [],
      min_effort: null,
    };
  }
  if (request !== rulesRequest) return;
  rules = answer;
  checked = { hive, model, effort };
  if (model === "") accepts = answer;
  renderSetup();
}

async function start(): Promise<void> {
  if (reserveSaves > 0 && !(await reserveIsSaved())) return;
  const button = byId<HTMLButtonElement>("btn-start");
  button.disabled = true;
  // What the hive's rules were checked for when Start was clicked, whatever
  // is typed into the boxes while the start is on its way.
  const choice = checked;
  // A role typed but not yet saved is saved first; a role that cannot be
  // saved stops the start, and the line under the box says why.
  if (!(await saveRole())) {
    renderSetup();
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
      say(text === null ? "" : `Could not save the model and effort: ${text}`);
      renderSetup();
      return;
    }
  }
  try {
    state = await invoke<ForagerState>("start_contributing");
    say("Started.");
    window.location.href = "simple-view.html";
    return;
  } catch (err) {
    state = await invoke<ForagerState>("get_state").catch(() => state);
    // A failure the relay line below already tells is not told again here.
    const text = failureText(err, state);
    say(text === null ? "" : `Could not start: ${text}`);
  }
  renderSetup();
  renderRelay();
}

document.addEventListener("DOMContentLoaded", async () => {
  const effort = byId<HTMLSelectElement>("effort");
  for (const level of EFFORT_LEVELS)
    effort.append(Object.assign(document.createElement("option"), { value: level, text: level }));
  effort.value = "high";

  // Leaving a box saves it, and the text that says so is above Start.
  keepInPlace(byId("btn-start"), byId("setup"));

  byId("hub-form").addEventListener("submit", (event) => {
    event.preventDefault();
    loadHives();
  });
  byId("btn-consent").addEventListener("click", () => {
    window.location.href = "consent.html";
  });
  byId("btn-start").addEventListener("click", start);
  byId("model").addEventListener("change", checkRules);
  // Typing a new model already makes the last answer stale.
  byId("model").addEventListener("input", () => {
    rulesRequest++;
    rules = null;
    renderSetup();
  });
  effort.addEventListener("change", checkRules);
  // A model typed or an effort picked is the contributor's own choice.
  const edited = () => {
    choiceEdited = true;
  };
  byId("model").addEventListener("input", edited);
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
  // A choice saved for a hive chosen earlier is shown and checked. Without
  // one, the hive says what it accepts before a model is typed.
  showSavedChoice();
  void checkRules();
  void listen<ForagerState>("forager://state", (next) => {
    state = next;
    renderRelay();
    renderReserve();
    renderRole();
    if (showSavedChoice()) void checkRules();
  });
  byId<HTMLInputElement>("hub-url").value = await invoke<string>("default_hub");
  await refreshJoined();
  await loadHives();
});
