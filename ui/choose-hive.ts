// Choose-hive screen: the hub's hives, joining through hivectl, and the
// chosen hive's rules set against the contributor's model and effort.

import {
  EFFORT_LEVELS,
  accessNote,
  canJoin,
  describeHive,
  hiveTitle,
  joinAddress,
  joinFailureText,
  markJoined,
  openWorkText,
  rulesSummary,
  startBlockedReason,
} from "./hive-choice.js";
import type { CheckResult, HubHive, JoinedHive, RulesCheck } from "./hive-choice.js";
import { relayStatusLines } from "./relay-status.js";
import type { RelayState } from "./relay-status.js";
import { invoke, listen } from "./tauri.js";

interface ForagerState extends RelayState {
  hive: { hub_url: string; hive_name: string } | null;
  setup: { consent: CheckResult };
}

const byId = <T extends HTMLElement>(id: string): T => {
  const el = document.getElementById(id);
  if (!el) throw new Error(`Missing element: ${id}`);
  return el as T;
};

let state: ForagerState | null = null;
let rules: RulesCheck | null = null;
let hubHives: HubHive[] = [];
let joined: JoinedHive[] = [];
// Counts rules checks, so an answer for an earlier model or effort is dropped.
let rulesRequest = 0;
let controlPending = false;

function say(text: string): void {
  byId("status").textContent = text;
}

// Why no task is running, where tasks run, and whether a newer Forager is
// out, as the service reports it.
function renderRelay(): void {
  byId("relay-status").textContent = state ? relayStatusLines(state).join(" ") : "";
  const stopped = !state?.relay || state.relay.status === "stopped";
  const held = state?.mode === "Paused" || state?.mode === "Draining";
  const finishing = state?.mode === "Draining" &&
    (state.reason?.FinishingBeforeQuit !== undefined || state.reason?.StopUnconfirmed !== undefined);
  const pause = byId<HTMLButtonElement>("btn-pause");
  pause.hidden = stopped && !held;
  pause.textContent = held ? "Resume" : "Pause";
  pause.disabled = controlPending || finishing;
  const drain = byId<HTMLButtonElement>("btn-drain");
  drain.hidden = stopped;
  drain.disabled = controlPending || held;
  byId<HTMLButtonElement>("btn-quit").disabled = controlPending;
  renderSetup();
}

function renderHives(): void {
  const list = byId<HTMLUListElement>("hives");
  list.replaceChildren();
  const hub = byId<HTMLInputElement>("hub-url").value;
  for (const hive of markJoined(hubHives, joined, hub)) {
    const item = document.createElement("li");
    const title = hiveTitle(hive);
    const name = document.createElement("h3");
    name.textContent = title;
    const description = document.createElement("p");
    description.className = "description";
    description.textContent = describeHive(hive);
    const work = document.createElement("p");
    work.className = "open-work";
    work.textContent = canJoin(hive) ? openWorkText(hive.open_work) : `Offline. ${openWorkText(hive.open_work)}`;
    const button = document.createElement("button");
    button.type = "button";
    button.className = "btn";
    const chosen = state?.hive?.hive_name === hive.name;
    button.textContent = chosen
      ? "Chosen"
      : !canJoin(hive)
        ? `${title} is offline`
        : hive.joined
          ? `Work for ${title}`
          : `Join ${title}`;
    button.disabled = chosen || !canJoin(hive);
    button.addEventListener("click", () => join(joinAddress(hive, hub), hive.name));
    item.append(name, description, work);
    const note = accessNote(hive);
    if (note !== null) {
      const access = document.createElement("p");
      access.className = "hint";
      access.textContent = note;
      const request = document.createElement("button");
      request.type = "button";
      request.className = "btn";
      request.textContent = "Request access in the browser";
      request.addEventListener("click", () => openHiveList(hub));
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
}

function renderJoined(): void {
  const list = byId<HTMLUListElement>("joined");
  list.replaceChildren();
  for (const hive of joined) {
    const item = document.createElement("li");
    const notes = [hive.active ? "asked first" : "", hive.disabled ? "taking no new work" : ""].filter(Boolean);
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
  byId("btn-consent").textContent = consent === "Ok" ? "Read the statement again" : "Read what Forager will do";

  byId("rules").textContent = rules ? rulesSummary(rules) : "";
  const datalist = byId<HTMLDataListElement>("accepted-models");
  datalist.replaceChildren(
    ...(rules?.accepted_models ?? []).map((model) => Object.assign(document.createElement("option"), { value: model })),
  );

  const why = startBlockedReason(hive, consent, rules);
  byId("start-why").textContent = why ?? "";
  byId<HTMLButtonElement>("btn-start").disabled = why !== null || controlPending ||
    state?.mode === "Paused" || state?.mode === "Draining" ||
    (state?.relay != null && state.relay.status !== "stopped");
}

function render(): void {
  renderHives();
  renderJoined();
  renderSetup();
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
    hubHives = await invoke<HubHive[]>("list_hub_hives", { hub });
    say(`${hubHives.length} hives on this hub.`);
  } catch (err) {
    hubHives = [];
    say(`Could not list the hub's hives: ${err}`);
  }
  render();
}

async function join(hub: string, hive: string): Promise<void> {
  say(`Joining ${hive}…`);
  try {
    state = await invoke<ForagerState>("join_hive", { hub, hive });
    rulesRequest++;
    rules = null;
    await refreshJoined();
    say(`Joined ${hive}.`);
    render();
    if (state.setup.consent !== "Ok") window.location.href = "consent.html";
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

async function checkRules(): Promise<void> {
  const hive = state?.hive?.hive_name;
  const model = byId<HTMLInputElement>("model").value.trim();
  const effort = byId<HTMLSelectElement>("effort").value;
  // The last answer was for another model or effort: Start waits for this one.
  const request = ++rulesRequest;
  rules = null;
  renderSetup();
  if (!hive || model === "") return;
  let answer: RulesCheck;
  try {
    answer = await invoke<RulesCheck>("check_hive_rules", { hive, model, effort });
  } catch (err) {
    answer = { can_start: false, why: `Could not check the hive's rules: ${err}`, accepted_models: [], min_effort: null };
  }
  if (request !== rulesRequest) return;
  rules = answer;
  renderSetup();
}

async function start(): Promise<void> {
  const button = byId<HTMLButtonElement>("btn-start");
  button.disabled = true;
  try {
    state = await invoke<ForagerState>("start_contributing");
    say("Started.");
  } catch (err) {
    say(`Could not start: ${err}`);
    state = await invoke<ForagerState>("get_state").catch(() => state);
  }
  renderSetup();
  renderRelay();
}

async function control(label: string, command: string, args?: Record<string, unknown>): Promise<void> {
  controlPending = true;
  renderRelay();
  try {
    state = await invoke<ForagerState>(command, args);
    say("");
  } catch (err) {
    say(`Could not ${label}: ${err}`);
    state = await invoke<ForagerState>("get_state").catch(() => state);
  } finally {
    controlPending = false;
    renderRelay();
  }
}

document.addEventListener("DOMContentLoaded", async () => {
  const effort = byId<HTMLSelectElement>("effort");
  for (const level of EFFORT_LEVELS) effort.append(Object.assign(document.createElement("option"), { value: level, text: level }));
  effort.value = "high";

  byId("hub-form").addEventListener("submit", (event) => {
    event.preventDefault();
    loadHives();
  });
  byId("btn-consent").addEventListener("click", () => {
    window.location.href = "consent.html";
  });
  byId("btn-start").addEventListener("click", start);
  byId("btn-pause").addEventListener("click", () => {
    const command = state?.mode === "Paused" || state?.mode === "Draining" ? "resume" : "pause";
    void control(command, command);
  });
  byId("btn-drain").addEventListener("click", () => {
    void control("stop taking new tasks", "set_no_new_tasks", { enabled: true });
  });
  const quit = byId<HTMLDialogElement>("quit-dialog");
  byId("btn-quit").addEventListener("click", () => {
    quit.returnValue = "";
    quit.showModal();
  });
  quit.addEventListener("close", () => {
    if (quit.returnValue === "finish" || quit.returnValue === "hand-back") {
      void control("quit safely", "quit", { finishFirst: quit.returnValue === "finish" });
    }
  });
  byId("model").addEventListener("change", checkRules);
  // Typing a new model already makes the last answer stale.
  byId("model").addEventListener("input", () => {
    rulesRequest++;
    rules = null;
    renderSetup();
  });
  effort.addEventListener("change", checkRules);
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
  void listen<ForagerState>("forager://state", (next) => {
    state = next;
    renderRelay();
  });
  byId<HTMLInputElement>("hub-url").value = await invoke<string>("default_hub");
  await refreshJoined();
  await loadHives();
});
