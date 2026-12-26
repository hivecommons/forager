// The model and effort of a hive: its own, on the Hives page, or the defaults,
// on the Preferences page. Kept free of the DOM for tests.
import { effortInName } from "./ai-tool.ts";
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
/// start; the window has to ask the hive about it before that.
export function startsWith(tool: string, own: ModelEffort, defaults: ModelEffort): ModelEffort {
  const model = own.model || defaults.model;
  const effort = effortInName(tool, model) ?? (own.effort || defaults.effort || FIRST_EFFORT);
  return { model, effort };
}

const rank = (effort: string) => EFFORT_LEVELS.findIndex((level) => level === effort);

/// What to say when `check` refuses the default model, which the hive follows
/// with effort `effort`, or null when it does not refuse the model: it takes
/// it, wants more effort, or could not be asked (`again`).
export function defaultRefusedText(
  model: string,
  effort: string,
  check: (RulesCheck & { again?: string }) | null,
  offer: ModelOffer | null,
): string | null {
  if (model === "" || !check || check.can_start || check.again) return null;
  if (check.min_effort && rank(effort) < rank(check.min_effort.toLowerCase())) return null;
  // The offer was asked for at the highest effort.
  if (offer?.models.includes(model)) return null;
  return `This hive does not accept your default model, ${model}. Choose one for this hive.`;
}
