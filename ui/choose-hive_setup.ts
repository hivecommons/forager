// The choose-hive screen's setup card: the models the chosen hive accepts
// for the AI tool, the rules the model and effort are checked against, and
// what Start saves for the hive's relay.

import {
  ANOTHER_MODEL,
  modelOptions,
  modelsNote,
  rulesSummary,
  startBlockedReason,
} from "./hive-choice.js";
import type { ModelOffer, RulesCheck } from "./hive-choice.js";
import { effortInName, toolOf } from "./ai-tool.js";
import { invoke } from "./tauri.js";
import { byId, state } from "./choose-hive.js";
import { renderChosen } from "./choose-hive_hives.js";
import { renderModelKept, renderRelay, starting } from "./choose-hive_start.js";

// `again` is there when the hive could not be asked: whether it can be asked
// again, or is being asked again.
type Answer = RulesCheck & { again?: "ready" | "asking" };
export let rules: Answer | null = null;
// The chosen hive's answer to a check with no model: what it accepts. Shown
// while there is no answer for a typed model.
export let accepts: RulesCheck | null = null;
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
export let checked: { hive: string; model: string; effort: string } | null = null;
// Whether a model was picked or typed or an effort picked in this visit. From
// then on a saved choice no longer replaces what is shown.
let choiceEdited = false;
// Counts rules checks, so an answer for an earlier model or effort is dropped.
let rulesRequest = 0;

// The model picked in the Model list, or the one typed in the Model name box
// when the list is on "Another model…". "" when there is none yet.
export function chosenModel(): string {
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

export function renderSetup(): void {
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

// Put the model and effort saved for the chosen hive's relay in the Model and
// Effort lists, unless the contributor has typed or picked one in this
// visit. Says whether a list changed, so the caller checks the rules again.
export function showSavedChoice(): boolean {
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

// Ask the chosen hive which of the models Forager offers for the chosen AI tool
// it accepts, once for each hive and tool. An answer for a hive or tool that is
// no longer the chosen one is dropped.
export async function loadOffer(again = false): Promise<void> {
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

export async function checkRules(): Promise<void> {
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
export function askModelsAgain(): void {
  if (offer && !offer.all_answered && !offerAgain) void loadOffer(true);
}

// Ask the hive again what it could not be asked. A press while it is being
// asked does nothing.
export function checkAgain(): void {
  if (rules?.again !== "ready") return;
  askModelsAgain();
  rules = { ...rules, why: "Asking the hive again…", again: "asking" };
  void checkRules();
}

// What was picked and answered for the other tool goes.
export function newTool(): void {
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

// The last answer is not about the model being typed: Start waits for one
// that is.
export function dropAnswer(): void {
  rulesRequest++;
  rules = null;
  renderSetup();
}

// A model picked or typed or an effort picked is the contributor's own choice.
export function markChoiceEdited(): void {
  choiceEdited = true;
}

// What was asked of the last hive goes, and the chosen hive is asked: it is
// asked for its offer of models, and its rules are checked for a choice
// saved for it.
export function resetRulesForHive(): void {
  rulesRequest++;
  rules = null;
  accepts = null;
  void loadOffer();
}
