// Choose-hive screen: the hub's hives, joining through hivectl, and the
// chosen hive's rules set against the contributor's model and effort.
//
// The screen is split into four files: this one holds what the parts of the
// screen share — the state the service reports, in one `page` object, and
// the helpers every part calls — and wires the page's controls;
// choose-hive-list.ts holds the hub's list of hives and joining;
// choose-hive-setup.ts the chosen hive's rules and the model and effort
// checked against them; choose-hive-start.ts the relay, the role, the share
// to keep and Start. The parts import nothing of the screen but this
// module: what one part needs from another is routed through it.

import { ANOTHER_MODEL, EFFORT_LEVELS } from "./hive-choice.js";
import type { CheckResult, RulesCheck } from "./hive-choice.js";
import type { RelayState } from "./relay-status.js";
import { toolOf } from "./ai-tool.js";
import { invoke, listen } from "./tauri.js";
import { keepInPlace } from "./keep-in-place.js";
import { loadHives, refreshJoined, renderHives, renderJoined } from "./choose-hive-list.js";
import {
  askModelsAgain,
  checkAgain,
  checkRules,
  chosenModel,
  loadOffer,
  newTool,
  renderSetup,
  showSavedChoice,
} from "./choose-hive-setup.js";
import { renderLimits, watchLimits } from "./choose-hive-limits.js";
import type { RelayLimits } from "./limits.js";
import {
  renderRelay,
  renderReserve,
  renderRole,
  renderTool,
  saveReserve,
  saveRole,
  saveTool,
  showInSidebar,
  start,
} from "./choose-hive-start.js";

// The parts of the screen reach each other's renders and checks through this
// module, so that no part imports another part.
export { renderChosen } from "./choose-hive-list.js";
export {
  checkRules,
  loadOffer,
  newTool,
  renderSetup,
  showSavedChoice,
} from "./choose-hive-setup.js";
export { renderModelKept, renderRelay, renderSidebar } from "./choose-hive-start.js";

export interface ForagerState extends RelayState {
  hive: { hub_url: string; hive_name: string } | null;
  // The running task, if there is one. This page only asks whether there is.
  task?: object | null;
  setup: { consent: CheckResult };
  // The share of the usage kept for the contributor, in percent. The service
  // sends it whether or not a relay runs.
  quota_reserve_percent?: number;
  // The limits of a relay for every hive, and the chosen hive's own.
  default_limits?: RelayLimits;
  hive_limits?: RelayLimits;
}

export const byId = <T extends HTMLElement>(id: string): T => {
  const el = document.getElementById(id);
  if (!el) throw new Error(`Missing element: ${id}`);
  return el as T;
};

// `again` is there when the hive could not be asked: whether it can be asked
// again, or is being asked again.
export type Answer = RulesCheck & { again?: "ready" | "asking" };

// What the parts of the screen share. It is one object because a module
// cannot assign to another module's variable.
export const page = {
  // The state the service reports, put here from whatever it answered.
  state: null as ForagerState | null,
  // The hive's answer to the last check of its rules.
  rules: null as Answer | null,
  // The chosen hive's answer to a check with no model: what it accepts. Shown
  // while there is no answer for a typed model.
  accepts: null as RulesCheck | null,
  // The hive, model and effort the answer in `rules` is for: what Start saves
  // for the hive's relay.
  checked: null as { hive: string; model: string; effort: string } | null,
  // Whether a model was picked or typed or an effort picked in this visit.
  // From then on a saved choice no longer replaces what is shown.
  choiceEdited: false,
  // Counts rules checks, so an answer for an earlier model or effort is
  // dropped.
  rulesRequest: 0,
  // Whether a start is on its way: Start was pressed and has no answer yet.
  starting: false,
  // The last save of the share to keep: whether it was made.
  reserveSaved: Promise.resolve(true),
  // The same for the last change of the limits.
  limitsSaved: Promise.resolve(true),
};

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
  renderLimits();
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
  const dropAnswer = () => {
    page.rulesRequest++;
    page.rules = null;
    renderSetup();
  };
  byId("model").addEventListener("change", () => {
    // "Another model…" with nothing typed yet is no question for a hive that
    // has already said what it accepts.
    const typing = byId<HTMLSelectElement>("model").value === ANOTHER_MODEL;
    if (typing && chosenModel() === "" && page.accepts !== null) dropAnswer();
    else void checkRules();
  });
  byId("model-name").addEventListener("change", checkRules);
  byId("model-name").addEventListener("input", dropAnswer);
  effort.addEventListener("change", checkRules);
  // A model picked or typed or an effort picked is the contributor's own
  // choice.
  const edited = () => {
    page.choiceEdited = true;
  };
  byId("model").addEventListener("change", edited);
  byId("model-name").addEventListener("input", edited);
  effort.addEventListener("change", edited);
  byId("role").addEventListener("change", () => void saveRole());
  watchLimits();
  byId("reserve").addEventListener("change", () => {
    page.reserveSaved = saveReserve();
  });
  // A change made with hivectl while Forager was in the background.
  window.addEventListener("focus", async () => {
    await refreshJoined();
    render();
  });

  try {
    page.state = await invoke<ForagerState>("get_state");
  } catch (err) {
    say(`Forager's background service is not answering: ${err}`);
  }
  renderRelay();
  renderReserve();
  renderLimits();
  renderRole();
  renderTool();
  // A choice saved for a hive chosen earlier is shown and checked. Without
  // one, the hive says what it accepts before a model is typed.
  void loadOffer();
  showSavedChoice();
  void checkRules();
  void listen<ForagerState>("forager://state", (next) => {
    const before = toolOf(page.state);
    const wasStarting = Boolean(page.state?.starting);
    page.state = next;
    // Before the card goes, so that Start can take the focus Cancel had.
    if (wasStarting !== Boolean(page.state.starting)) renderSetup();
    renderRelay();
    renderReserve();
    renderLimits();
    renderRole();
    renderTool();
    // Chosen on another page or in another window.
    if (toolOf(page.state) !== before) return newTool();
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
