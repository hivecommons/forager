// Choose-hive screen: the hub's hives, joining through hivectl, and the
// chosen hive's rules set against the contributor's model and effort.
//
// The screen is split into four files: this one holds the state the service
// reports and the wiring of the page's controls, choose-hive_hives.ts the
// hub's list of hives and joining, choose-hive_setup.ts the chosen hive's
// rules and the model and effort checked against them, and
// choose-hive_start.ts the relay, the role, the share to keep and Start.

import { ANOTHER_MODEL, EFFORT_LEVELS } from "./hive-choice.js";
import type { CheckResult } from "./hive-choice.js";
import type { RelayState } from "./relay-status.js";
import { toolOf } from "./ai-tool.js";
import { invoke, listen } from "./tauri.js";
import { keepInPlace } from "./keep-in-place.js";
import { loadHives, refreshJoined, renderHives, renderJoined } from "./choose-hive_hives.js";
import {
  accepts,
  askModelsAgain,
  checkAgain,
  checkRules,
  chosenModel,
  dropAnswer,
  loadOffer,
  markChoiceEdited,
  newTool,
  renderSetup,
  showSavedChoice,
} from "./choose-hive_setup.js";
import {
  renderRelay,
  renderReserve,
  renderRole,
  renderTool,
  reservePicked,
  saveRole,
  saveTool,
  showInSidebar,
  start,
} from "./choose-hive_start.js";

export interface ForagerState extends RelayState {
  hive: { hub_url: string; hive_name: string } | null;
  // The running task, if there is one. This page only asks whether there is.
  task?: object | null;
  setup: { consent: CheckResult };
  // The share of the usage kept for the contributor, in percent. The service
  // sends it whether or not a relay runs.
  quota_reserve_percent?: number;
}

export const byId = <T extends HTMLElement>(id: string): T => {
  const el = document.getElementById(id);
  if (!el) throw new Error(`Missing element: ${id}`);
  return el as T;
};

// The state the service reports. Read through the pages of this screen; put
// here by `setState`, from whatever the service answered.
export let state: ForagerState | null = null;

export function setState(next: ForagerState | null): void {
  state = next;
}

// Say something in the status line. What Start did stays there until another
// control is used: a list of hives that arrives late does not replace it.
export function say(text: string): void {
  if (byId("btn-start").nextElementSibling === byId("status")) return;
  byId("status").textContent = text;
}

// Put the status line and the relay line after `id`: the hub form at the top
// of the page, or the Start button once it is pressed, so that what Start did
// is said where the contributor is looking.
export function showNewsAfter(id: "hub-form" | "btn-start"): void {
  const status = byId("status");
  if (byId(id).nextElementSibling !== status) byId(id).after(status, byId("relay-status"));
  // The lines are back in the room keepStartInPlace kept for them.
  if (id === "hub-form") byId(id).style.paddingBottom = "";
}

export function render(): void {
  renderHives();
  renderJoined();
  renderSetup();
  renderReserve();
  renderRole();
  renderTool();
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
  byId("model").addEventListener("change", markChoiceEdited);
  byId("model-name").addEventListener("input", markChoiceEdited);
  effort.addEventListener("change", markChoiceEdited);
  byId("role").addEventListener("change", () => void saveRole());
  byId("reserve").addEventListener("change", reservePicked);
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
