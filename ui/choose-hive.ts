// Choose-hive screen: the hub's hives, joining through hivectl, and the
// chosen hive's rules set against the contributor's model and effort.
//
// The screen is split into files: this one holds what the parts of the
// screen share — the state the service reports, in one `page` object, and
// the helpers every part calls — and wires the page's controls;
// choose-hive-list.ts holds the hub's list of hives and joining;
// choose-hive-joined.ts the list of the hives already joined;
// choose-hive-address.ts joining a hive by its own address;
// choose-hive-linked.ts the card of a hive opened from its page;
// choose-hive-setup.ts the chosen hive's rules and the model and effort
// checked against them; choose-hive-saved-tool.ts the AI tool saved on the
// hive's hivectl profile; choose-hive-limits.ts the limits;
// choose-hive-start.ts the relay, the role, the share to keep and Start. The parts import nothing of the screen but this
// module: what one part needs from another is routed through it.

import { EFFORT_LEVELS } from "./hive-choice.js";
import type { CheckResult, RulesCheck } from "./hive-choice.js";
import type { RelayState, RelaySummary } from "./relay-status.js";
import { toolOf } from "./ai-tool.js";
import { onToolPick } from "./tool-tiles.js";
import type { ToolState } from "./ai-tool.js";
import { invoke, listen } from "./commands.js";
import { keepInPlace } from "./keep-in-place.js";
import { wireAddress } from "./choose-hive-address.js";
import { openLinkedHive } from "./choose-hive-linked.js";
import { refreshJoined, renderJoined } from "./choose-hive-joined.js";
import { loadHives, renderHives } from "./choose-hive-list.js";
import {
  ableRelays,
  askModelsAgain,
  checkAgain,
  checkRules,
  dropAnswer,
  goToRelays,
  loadOffer,
  nameMissing,
  newTool,
  renderSetup,
  showSavedChoice,
} from "./choose-hive-setup.js";
import { wireSavedHiveTool } from "./choose-hive-saved-tool.js";
import { renderLimits, watchDefaults } from "./choose-hive-limits.js";
import type { RelayLimits } from "./limits.js";
import type { ModelEffort } from "./default-model.js";
import {
  renderRelay,
  renderRole,
  renderTool,
  saveRole,
  saveTool,
  showInSidebar,
  start,
} from "./choose-hive-start.js";

// The parts of the screen reach each other's renders and checks through this
// module, so that no part imports another part.
export {
  chip,
  isHttp,
  joinParts,
  pushButton,
  renderChosenAddress,
  shownAddress,
  startWaitsForHttp,
  showReason,
  textLine,
} from "./choose-hive-address.js";
export { clearLinkedHive, renderLinkedHive } from "./choose-hive-linked.js";
export { joinedHives, refreshJoined } from "./choose-hive-joined.js";
export { renderLimits } from "./choose-hive-limits.js";
export { accessHub, isListed, join, openHiveList, renderChosen } from "./choose-hive-list.js";
export {
  checkRules,
  dropAnswer,
  loadOffer,
  newTool,
  renderSetup,
  saveChoice,
  showSavedChoice,
} from "./choose-hive-setup.js";
export { renderModelKept, renderRelay, renderSidebar, start } from "./choose-hive-start.js";

export interface ForagerState extends RelayState {
  hive: { hub_url: string; hive_name: string } | null;
  // The running task, if there is one. This page only asks whether there is.
  task?: object | null;
  setup: { consent: CheckResult };
  // The chosen hive's address is without encryption and that is not accepted.
  http_unaccepted?: boolean;
  // The model and effort of every hive without its own, and the chosen hive's
  // own; an empty one is not chosen. A service from before there were defaults
  // sends neither: the choice is then the hive's, saved by Start.
  default_model?: ModelEffort;
  hive_model?: ModelEffort;
  // The AI tool the chosen hive has of its own, and the one of every other hive.
  hive_tool?: string;
  defaults?: ToolState["defaults"];
  // The added relays Forager runs, and the AI tool of one where hivectl's own
  // record does not say it.
  relays?: RelaySummary[];
  relay_tools?: Record<string, string>;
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
  // The hive, model and effort the answer in `rules` is for: what the hive's
  // relay is started with.
  checked: null as { hive: string; model: string; effort: string } | null,
  // What is saved for that: the hive's own model and effort, either empty when
  // it follows the default.
  choice: null as { hive: string; model: string; effort: string } | null,
  // The last save of it. The next one waits for it.
  choiceSaved: Promise.resolve() as Promise<unknown>,
  // Whether a model was picked or typed or an effort picked in this visit.
  // From then on a saved choice no longer replaces what is shown.
  choiceEdited: false,
  // Counts rules checks, so an answer for an earlier model or effort is
  // dropped.
  rulesRequest: 0,
  // Which of them the hive is asked, or was last asked.
  rulesAsked: -1,
  // Whether a start is on its way: Start was pressed and has no answer yet.
  starting: false,
  // The last change of the limits: whether it was saved.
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
  wireAddress();
  wireSavedHiveTool();
  byId("btn-consent").addEventListener("click", () => {
    window.location.href = "consent.html";
  });
  byId("btn-start").addEventListener("click", start);
  byId("btn-check-again").addEventListener("click", checkAgain);
  byId("btn-models-again").addEventListener("click", askModelsAgain);
  byId("btn-add-relay").addEventListener("click", goToRelays);
  onToolPick(byId("tool"), (tool) => void saveTool(tool));
  byId("model").addEventListener("change", () => {
    // "Another model…" with nothing typed yet is no question for a hive that
    // has already said what it accepts.
    if (nameMissing() && page.accepts !== null) dropAnswer();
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
  watchDefaults();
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
    const defaults = JSON.stringify(page.state?.default_model);
    const relays = JSON.stringify(ableRelays());
    page.state = next;
    if (!byId("linked-setup").hidden) renderSetup();
    // Before the card goes, so that Start can take the focus Cancel had.
    if (wasStarting !== Boolean(page.state.starting) || relays !== JSON.stringify(ableRelays()))
      renderSetup();
    renderRelay();
    renderLimits();
    renderRole();
    renderTool();
    // Chosen on another page or in another window.
    if (toolOf(page.state) !== before) return newTool();
    void loadOffer();
    // The hive follows a default that changed on another page.
    const followed = defaults !== JSON.stringify(page.state.default_model);
    if (showSavedChoice() || followed) void checkRules();
  });
  void listen<null>("forager://disconnected", () =>
    showInSidebar("disconnected", "Not connected", ""),
  );
  byId<HTMLInputElement>("hub-url").value = await invoke<string>("default_hub");
  // Neither list waits for the other.
  const joined = refreshJoined().then(render);
  await loadHives();
  // A link that opened Forager at a hive names it here, once the hub's list
  // is there to say whether the hive is on it.
  await joined;
  void openLinkedHive();
});
