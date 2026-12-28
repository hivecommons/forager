// The model and effort of a hive: its own, on the Hives page, or the defaults,
// on the Preferences page. Kept free of the DOM for tests.
import { effortInName, toolInfo } from "./ai-tool.ts";
import { EFFORT_LEVELS } from "./hive-choice.ts";
import type { ModelOffer, RulesCheck } from "./hive-choice.ts";

/// A model and effort as the service keeps them. An empty one is not chosen.
export interface ModelEffort {
  model: string;
  effort: string;
}

/// The effort when neither the hive nor the defaults have one, as in the
/// service (`FIRST_EFFORT` in `settings.rs`).
export const FIRST_EFFORT = "high";

export const USES_DEFAULTS = "This hive uses your defaults.";

/// What a hive with its `own` values starts with. The service decides it at a
/// start; the window has to ask the hive about it before that. Nothing for a
/// tool that chooses both itself. A tool that keeps its own effort is asked for
/// at the first one, whatever is saved.
export function startsWith(tool: string, own: ModelEffort, defaults: ModelEffort): ModelEffort {
  const { choosesModel, ownEffort } = toolInfo(tool);
  if (choosesModel) return { model: "", effort: "" };
  const model = own.model || defaults.model;
  if (ownEffort) return { model, effort: FIRST_EFFORT };
  const effort = effortInName(tool, model) ?? (own.effort || defaults.effort || FIRST_EFFORT);
  return { model, effort };
}

const rank = (effort: string) => EFFORT_LEVELS.findIndex((level) => level === effort);

/// What to say when `check` refuses the default model, which the hive follows
/// with effort `effort`, or null when it does not refuse the model: it takes
/// it, wants more effort, or could not be asked (`again`). A hive lists its
/// models only when it refuses the model: that tells the two apart for a `tool`
/// that keeps its own effort.
export function defaultRefusedText(
  model: string,
  effort: string,
  check: (RulesCheck & { again?: string }) | null,
  offer: ModelOffer | null,
  tool = "claude",
): string | null {
  if (model === "" || !check || check.can_start || check.again) return null;
  const tooLow = toolInfo(tool).ownEffort
    ? check.accepted_models.length === 0
    : rank(effort) < rank(check.min_effort?.toLowerCase() ?? "");
  if (check.min_effort && tooLow) return null;
  // The offer was asked for at the highest effort.
  if (offer?.models.includes(model)) return null;
  return `This hive does not accept your default model, ${model}. Choose one for this hive.`;
}
