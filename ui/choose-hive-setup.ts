// The choose-hive screen's setup card: the models the chosen hive accepts
// for the AI tool, the rules the model and effort are checked against, and
// what is saved as the hive's own.

import {
  ANOTHER_MODEL,
  ASKING_AGAIN,
  ASKING_RULES,
  EFFORT_LEVELS,
  modelOptions,
  modelsNote,
  rulesSummary,
  savedToolAction,
  savedToolText,
  startBlockedReason,
  unreadModelText,
  cleanRole,
} from "./hive-choice.js";
import type { ModelOffer, ToolRelay } from "./hive-choice.js";
import {
  renderSavedHiveTool,
  savedToolChangeable,
  savedToolDraft,
  savingHiveTool,
} from "./choose-hive-saved-tool.js";
import { effortInName, showModelChoice, toolOf } from "./ai-tool.js";
import { knownNames } from "./relay-copies.js";
import { keepPrefill, suggestedName } from "./relay-prefill.js";
import { relaysWith } from "./relays-model.js";
import { invoke } from "./commands.js";
import { defaultRefusedText, FIRST_EFFORT, startsWith } from "./default-model.js";
import type { ModelEffort } from "./default-model.js";
import { fillList, limitsSavedText } from "./limits.js";
import {
  byId,
  joinedHives,
  page,
  renderChosen,
  renderChosenAddress,
  renderLinkedHive,
  renderLimits,
  renderModelKept,
  renderRelay,
  showReason,
  startWaitsForHttp,
} from "./choose-hive.js";
import type { Answer, ForagerState } from "./choose-hive.js";

// Which of the models Forager offers for the chosen AI tool the hive accepts;
// null while it is being asked. `offerFor` is that hive and tool.
let offer: ModelOffer | null = null;
let offerFor: string | null = null;
// Whether the hive is being asked again, because `offer` is not complete.
let offerAgain = false;
// Counts those questions, so the answer to an earlier one is dropped.
let offerRequest = 0;
// The hive the lists were last filled in for.
let choiceFor: string | null = null;
const NONE: ModelEffort = { model: "", effort: "" };
// Stands for the answer about the hive's rules while the hive is being asked.
const ASKING: Answer = {
  can_start: false,
  why: ASKING_RULES,
  accepted_models: [],
  min_effort: null,
};

// The model picked in the Model list, or the one typed in the Model name box
// when the list is on "Another model…". "" when there is none yet, and when the
// hive follows the default.
function chosenModel(): string {
  const picked = byId<HTMLSelectElement>("model").value;
  return picked === ANOTHER_MODEL ? byId<HTMLInputElement>("model-name").value.trim() : picked;
}

// Whether "Another model…" is picked and its name is still to be typed.
export function nameMissing(): boolean {
  return byId<HTMLSelectElement>("model").value === ANOTHER_MODEL && chosenModel() === "";
}

// What the service has saved as the hive's own model and effort.
function savedChoice(): ModelEffort {
  const state = page.state;
  return (state?.default_model ? state.hive_model : state?.relay_model) ?? NONE;
}

// The hive's own model and effort, as the lists have them.
function shownChoice(): ModelEffort {
  const effort = byId<HTMLSelectElement>("effort");
  const model = chosenModel();
  const saved = savedChoice();
  // An effort that the model's name says is not one of the hive's own.
  const named = saved.model === model ? saved.effort : "";
  return { model, effort: effort.disabled && page.state?.default_model ? named : effort.value };
}

// The text of the default model when the hive refuses it, or null.
function refusedDefault(): string | null {
  const model = page.state?.default_model?.model ?? "";
  if (chosenModel() !== "" || nameMissing()) return null;
  const effort = page.checked?.effort ?? "";
  return defaultRefusedText(model, effort, page.rules, offer, toolOf(page.state));
}

// Fill the Model list and show the Model name box when it is asked for. What
// is picked stays picked.
function renderModels(): void {
  const select = byId<HTMLSelectElement>("model");
  const picked = select.value;
  const kept = [savedChoice().model, picked === ANOTHER_MODEL ? "" : picked];
  const models = modelOptions(offer, [page.accepts, page.rules], kept, toolOf(page.state));
  const usual = page.state?.default_model?.model;
  const first = usual && refusedDefault() === null ? `Default (${usual})` : "Choose a model";
  fillList(select, [
    ["", first],
    ...models.map((model): [string, string] => [model, model]),
    [ANOTHER_MODEL, "Another model…"],
  ]);
  const typed = picked === ANOTHER_MODEL;
  byId("model-name-field").hidden = !typed;
  renderEffort();
  const own = page.state?.default_model ? savedChoice() : NONE;
  byId("model-own").textContent = own.model === "" ? "" : " · own";
  const ownEffort = own.effort !== "" && !byId<HTMLSelectElement>("effort").disabled;
  byId("effort-own").textContent = ownEffort ? " · own" : "";
}

// The name of an agy model says its effort, so there is none to pick beside it.
function renderEffort(): void {
  const effort = byId<HTMLSelectElement>("effort");
  const defaults = page.state?.default_model;
  const levels = EFFORT_LEVELS.map((level): [string, string] => [level, level]);
  if (defaults) levels.unshift(["", `Default (${defaults.effort || FIRST_EFFORT})`]);
  fillList(effort, levels);
  const model = chosenModel() || (nameMissing() ? "" : (defaults?.model ?? ""));
  const named = effortInName(toolOf(page.state), model);
  if (named !== null) effort.value = named;
  else if (effort.disabled && defaults) effort.value = savedChoice().effort;
  effort.disabled = named !== null;
  byId("unread-model").textContent = unreadModelText(model, toolOf(page.state));
}

// "Try again" stands beside the reason that the hive could not be asked, and
// keeps the focus while the hive is asked again. When it goes, the focus goes
// to what is next. Without such a reason it stands beside the note that the
// Model list is not complete.
function renderTryAgain(): void {
  const check = byId("btn-check-again");
  const models = byId("btn-models-again");
  const focused = [check, models].includes(document.activeElement as HTMLElement);
  check.hidden = !page.rules?.again || byId("start-why").textContent !== page.rules.why;
  check.setAttribute("aria-disabled", String(page.rules?.again === "asking"));
  // A question asked with the other button does not bring this one.
  const unasked = offerAgain && models.hidden;
  models.hidden = !check.hidden || !offer || offer.all_answered || unasked;
  models.setAttribute("aria-disabled", String(offerAgain));
  if (!focused || !check.hidden || !models.hidden) return;
  const start = byId<HTMLButtonElement>("btn-start");
  const list = byId(byId("model-itself").hidden ? "model" : "tool");
  const target = list.querySelector<HTMLElement>('[aria-checked="true"]') ?? list;
  (start.disabled ? target : start).focus();
}

// The added relays of the chosen hive that run the chosen AI tool.
export function ableRelays(): ToolRelay[] {
  return page.state
    ? relaysWith(page.state, joinedHives(), savedToolDraft() ?? toolOf(page.state))
    : [];
}

// Go to Your relays. Without a relay there for the chosen AI tool, its Add a
// relay form is filled in with what is chosen here.
export function goToRelays(): void {
  const hive = page.state?.hive?.hive_name;
  if (hive === undefined) return;
  if (ableRelays().length === 0) {
    const draft = savedToolDraft();
    const tool = draft ?? toolOf(page.state);
    const defaults = nameMissing() ? NONE : (page.state?.default_model ?? NONE);
    const starts = startsWith(tool, draft ? NONE : shownChoice(), draft ? NONE : defaults);
    const typed = byId<HTMLSelectElement>("model").value === ANOTHER_MODEL;
    // A default the hive refuses is not carried over.
    const model = refusedDefault() === null ? starts.model : "";
    keepPrefill({
      hive,
      name: suggestedName(hive, tool, knownNames(hive, joinedHives())),
      role: cleanRole(byId<HTMLInputElement>("role").value) ?? "",
      tool,
      model,
      effort: starts.effort,
      typed: !draft && typed,
    });
  }
  window.location.href = "relays.html";
}

export function renderSetup(): void {
  const section = byId("setup");
  const hive = page.state?.hive?.hive_name ?? null;
  section.hidden = renderLinkedHive() || hive === null;
  if (hive === null || section.hidden) return;
  renderChosen(hive);
  renderChosenAddress();

  const consent = page.state?.setup.consent ?? { Missing: { fix: "" } };
  // Until the contributor has agreed, reading it is the one thing to do. After
  // that, Help has it under "What you agreed to".
  byId("consent-line").hidden = consent === "Ok";
  byId("btn-consent").classList.toggle("btn-primary", consent !== "Ok");

  showModelChoice(toolOf(page.state));
  renderModels();
  byId("model-note").textContent = modelsNote(
    offerAgain ? null : offer,
    [page.accepts, page.rules],
    toolOf(page.state),
  );
  const shown = page.rules ?? page.accepts;
  // Patterns are of use only when Forager has no model of its own to offer.
  const withPatterns = offer !== null && offer.models.length === 0;
  const saved = joinedHives().find(({ name }) => name === hive);
  const able = ableRelays();
  renderSavedHiveTool(saved?.own_tools ?? []);
  const picked = savedToolDraft() ?? toolOf(page.state);
  const another =
    consent === "Ok" ? savedToolText(saved, picked, able, savedToolChangeable()) : null;
  // What the hive accepts is of no use for a tool that cannot run here.
  byId("rules").textContent =
    shown && another === null ? rulesSummary(shown, withPatterns, toolOf(page.state)) : "";

  // While a start is on its way, Start is unavailable and needs no reason.
  const busy = page.starting || Boolean(page.state?.starting) || savingHiveTool();
  const blocked = startBlockedReason(
    hive,
    consent,
    page.rules,
    startWaitsForHttp(),
    toolOf(page.state),
  );
  const refused = consent === "Ok" ? refusedDefault() : null;
  const asking = page.rules === null && page.rulesAsked === page.rulesRequest;
  const waits = asking ? startBlockedReason(hive, consent, ASKING, startWaitsForHttp()) : blocked;
  const why = busy ? "" : (another ?? refused ?? waits);
  showReason(byId("start-why"), why ?? "");
  byId<HTMLButtonElement>("btn-start").disabled = busy || why !== null;
  const onward = byId("btn-add-relay");
  onward.hidden = busy || another === null;
  // Written only when it changes: a press on the button can redraw this, as it
  // does after typing a model name, and new text under the pointer loses the
  // click in WebKit.
  const action = savedToolAction(picked, able);
  if (onward.textContent !== action) onward.textContent = action;
  renderModelKept();
  renderTryAgain();
  renderLimits();
}

// Put the model and effort saved for the chosen hive's relay in the Model and
// Effort lists, unless the contributor has typed or picked one in this
// visit. Says whether a list changed, so the caller checks the rules again.
export function showSavedChoice(): boolean {
  const hive = page.state?.hive?.hive_name ?? null;
  // What was picked for another hive is not this one's own.
  if (page.state?.default_model && hive !== choiceFor) page.choiceEdited = false;
  choiceFor = hive;
  const saved = savedChoice();
  if ((saved.model === "" && !page.state?.default_model) || page.choiceEdited) return false;
  const effort = byId<HTMLSelectElement>("effort");
  const shown = shownChoice();
  if (!nameMissing() && shown.model === saved.model && shown.effort === saved.effort) return false;
  // Puts the saved model in the list, whether or not the hive accepts it.
  renderModels();
  byId<HTMLSelectElement>("model").value = saved.model;
  effort.value = saved.effort;
  return true;
}

// Save the hive's own model and effort, after a save that is still on its way.
export async function saveChoice(choice: ModelEffort & { hive: string }): Promise<void> {
  const save = page.choiceSaved.then(() => invoke<ForagerState>("set_relay_model", { ...choice }));
  page.choiceSaved = save.catch(() => {});
  const answer = await save;
  if (!page.state?.default_model) return;
  page.state = answer;
  const shown = shownChoice();
  // What is shown is what is saved: a change made elsewhere can replace it.
  if (shown.model === choice.model && shown.effort === choice.effort) page.choiceEdited = false;
}

// Save a choice that the hive accepted. A service from before there were
// defaults gets it from Start.
async function keepChoice(): Promise<void> {
  const { choice, rulesRequest } = page;
  // Compared with what is saved once an earlier save is made.
  await page.choiceSaved;
  if (!choice || rulesRequest !== page.rulesRequest || savingHiveTool()) return;
  if (!page.state?.default_model || !page.rules?.can_start) return;
  const saved = savedChoice();
  if (choice.model === saved.model && choice.effort === saved.effort) return;
  let text = limitsSavedText(choice.hive, false);
  try {
    await saveChoice(choice);
  } catch (err) {
    text = `Could not save the model and effort: ${err}`;
  }
  if (page.state?.hive?.hive_name !== choice.hive) return;
  renderSetup();
  byId("limits-status").textContent = text;
}

// The last answer is not about what is chosen now: Start waits for one that is.
export function dropAnswer(): void {
  page.rulesRequest++;
  page.rules = null;
  renderSetup();
}

// Ask the chosen hive which of the models Forager offers for the chosen AI tool
// it accepts, once for each hive and tool. An answer for a hive or tool that is
// no longer the chosen one is dropped.
export async function loadOffer(again = false): Promise<void> {
  const hive = page.state?.hive?.hive_name ?? null;
  const asked = hive === null ? null : `${hive}/${toolOf(page.state)}`;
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

export async function checkRules(): Promise<void> {
  const hive = page.state?.hive?.hive_name;
  renderEffort();
  const own = shownChoice();
  // Without a name typed there is no model, not the default one.
  const defaults = nameMissing() ? NONE : (page.state?.default_model ?? NONE);
  const { model, effort } = startsWith(toolOf(page.state), own, defaults);
  // The last answer was for another model or effort: Start waits for this one.
  const request = ++page.rulesRequest;
  if (hive) page.rulesAsked = request;
  if (page.rules?.again !== "asking") page.rules = null;
  renderSetup();
  // With no model typed the hive is still asked: that answer starts nothing,
  // and says what the hive accepts.
  if (!hive) return;
  let answer: Answer;
  try {
    answer = await invoke<Answer>("check_hive_rules", { hive, model, effort });
  } catch (err) {
    answer = {
      can_start: false,
      why: `Could not check the hive's rules: ${err}`,
      accepted_models: [],
      min_effort: null,
      again: "ready",
    };
  }
  if (request !== page.rulesRequest) return;
  page.rules = answer;
  page.checked = { hive, model, effort };
  page.choice = page.state?.default_model ? { hive, ...own } : page.checked;
  if (model === "") page.accepts = answer;
  renderSetup();
  void keepChoice();
}

// Ask the hive again about the models it did not answer for, if there are any.
// A press while it is being asked does nothing.
export function askModelsAgain(): void {
  if (offer && !offer.all_answered && !offerAgain) void loadOffer(true);
}

// Ask the hive again what it could not be asked. A press while it is being
// asked does nothing.
export function checkAgain(): void {
  if (page.rules?.again !== "ready") return;
  askModelsAgain();
  page.rules = { ...page.rules, why: ASKING_AGAIN, again: "asking" };
  void checkRules();
}

// What was picked and answered for the other tool goes. Done when the hive
// has answered about what is chosen now.
export function newTool(): Promise<void> {
  page.rulesRequest++;
  page.rules = null;
  page.accepts = null;
  page.checked = null;
  page.choice = null;
  page.choiceEdited = false;
  byId<HTMLSelectElement>("model").value = "";
  if (page.state?.default_model) byId<HTMLSelectElement>("effort").value = "";
  byId<HTMLInputElement>("model-name").value = "";
  void loadOffer();
  showSavedChoice();
  renderRelay();
  return checkRules();
}
