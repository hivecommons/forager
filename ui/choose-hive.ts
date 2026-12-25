// Choose-hive screen: the hub's hives, joining through hivectl, and the
// chosen hive's rules set against the contributor's model and effort.

import { ANOTHER_MODEL, EFFORT_LEVELS, joinFailureText, latestOnly, STALE } from "./hive-choice.js";
import type { HubHive } from "./hive-choice.js";
import { failureText, startFailure } from "./relay-status.js";
import { toolOf } from "./ai-tool.js";
import { invoke, listen } from "./tauri.js";
import { keepInPlace } from "./keep-in-place.js";
import {
  LOADING,
  byId,
  page,
  renderRelay,
  renderReserve,
  renderRole,
  renderSidebar,
  saveReserve,
  saveRole,
  say,
  showInSidebar,
  showNewsAfter,
} from "./choose-hive-page.js";
import type { ForagerState } from "./choose-hive-page.js";
import { describeHives, refreshJoined, renderHives, renderJoined } from "./choose-hive-list.js";
import {
  askModelsAgain,
  checkAgain,
  checkRules,
  chosenModel,
  loadOffer,
  newTool,
  renderSetup,
  renderTool,
  saveTool,
  showSavedChoice,
} from "./choose-hive-setup.js";

// The last save of the share to keep: whether it was made.
let reserveSaved = Promise.resolve(true);

// An answer for a hub that has since been replaced by another load is dropped.
const listHubHives = latestOnly((hub: string) => invoke<HubHive[]>("list_hub_hives", { hub }));

// Wait for a save of the share to keep that Start must not overtake. Says
// whether it was made: if not, the line under its box says why.
async function reserveIsSaved(): Promise<boolean> {
  byId<HTMLButtonElement>("btn-start").disabled = true;
  const saved = await reserveSaved;
  renderSetup();
  if (!saved) byId("reserve-status").scrollIntoView({ block: "nearest" });
  return saved;
}

function render(): void {
  renderHives(join);
  renderJoined();
  renderSetup();
  renderReserve();
  renderRole();
  renderTool();
}

async function loadHives(): Promise<void> {
  const hub = byId<HTMLInputElement>("hub-url").value;
  say(LOADING);
  if (page.hubHives.length === 0) {
    page.hubNote = LOADING;
    renderHives(join);
  }
  try {
    const answer = await listHubHives(hub);
    if (answer === STALE) return;
    page.hubHives = answer;
    say(`${page.hubHives.length} hives on this hub.`);
  } catch (err) {
    page.hubHives = [];
    say(`Could not list the hub's hives: ${err}`);
  }
  page.hubNote = "No hives listed yet.";
  render();
  void describeHives();
}

async function join(hub: string, address: string, hive: string): Promise<void> {
  showNewsAfter("hub-form");
  byId("rules").hidden = false;
  say(`Joining ${hive}…`);
  try {
    page.state = await invoke<ForagerState>("join_hive", { hub, address, hive });
    renderSidebar();
    page.rulesRequest++;
    page.rules = null;
    page.accepts = null;
    void loadOffer();
    // A choice saved for this hive is what the rules are checked for below.
    showSavedChoice();
    // What was said about the last hive's role is not about this one's.
    byId("role-status").textContent = "";
    await refreshJoined();
    say(`Joined ${page.state.hive?.hive_name ?? hive}.`);
    render();
    if (page.state.setup.consent !== "Ok") {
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
  page.starting = false;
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
  if (page.reserveSaves > 0 && !(await reserveIsSaved())) return;
  const button = byId<HTMLButtonElement>("btn-start");
  const focused = document.activeElement === button;
  button.disabled = true;
  page.starting = true;
  keepStartInPlace(() => {
    showNewsAfter("btn-start");
    renderRelay();
    byId("status").textContent = "Starting…";
  });
  byId("status").scrollIntoView({ block: "nearest" });
  // What the hive's rules were checked for when Start was clicked, whatever
  // is typed into the boxes while the start is on its way.
  const choice = page.checked;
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
      const text = failureText(err, page.state);
      startFailed(text === null ? "" : `Could not save the model and effort: ${text}`, focused);
      return;
    }
  }
  try {
    page.state = await invoke<ForagerState>("start_contributing");
    byId("status").textContent = "Started.";
    window.location.href = "simple-view.html";
  } catch (err) {
    page.state = await invoke<ForagerState>("get_state").catch(() => page.state);
    // A failure the relay line already tells is not told again here.
    const text = failureText(err, page.state);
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
  // A model picked or typed or an effort picked is the contributor's own choice.
  const edited = () => {
    page.choiceEdited = true;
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
    page.state = await invoke<ForagerState>("get_state");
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
    const before = toolOf(page.state);
    const wasStarting = Boolean(page.state?.starting);
    page.state = next;
    // Before the card goes, so that Start can take the focus Cancel had.
    if (wasStarting !== Boolean(page.state.starting)) renderSetup();
    renderRelay();
    renderReserve();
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
