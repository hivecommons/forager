// What the choose-hive and consent screens show, kept apart from the page so
// it can be tested without a window.

import { TOOLS, toolInfo, toolOf } from "./ai-tool.ts";
import { errorCode } from "./service-error.ts";
import { newTasks } from "./relay-status.ts";

export { EFFORT_LEVELS } from "./ai-tool.ts";

// What the box of a list of hives says until the list is there.
export const LOADING = "Loading hives…";

// A hive on the hub, as `list_hub_hives` sends it.
export interface HubHive {
  name: string;
  description: string | null;
  // null when the hub does not report it: unknown, not zero.
  open_work: number | null;
  hub_url: string | null;
  org?: string | null;
  // The project's display name and its primary repository (owner/name).
  title?: string | null;
  repository?: string | null;
  // null or missing when the hub does not say; only false means offline.
  online?: boolean | null;
  // The hive asks contributors to request access on the hub's page first.
  needs_access?: boolean;
  joined: boolean;
}

// A hive hivectl has a profile for, as `joined_hives` sends it.
export interface JoinedHive {
  name: string;
  hub: string;
  active: boolean;
  disabled: boolean;
  // The AI tools the hive's own relay can run, when hivectl has one saved for
  // the hive. Missing when it has none: then it runs any.
  own_tools?: string[];
  // The named relays saved beside the hive's own. Missing when there are
  // none, or when hivectl is too old to list them.
  relays?: string[];
  // The AI tool saved for each of them, by relay name.
  relay_tools?: Record<string, string>;
  /// The model and effort hivectl has saved for each of them, by name.
  relay_models?: Record<string, { model: string; effort: string }>;
}

// The hive that answers at an address the contributor typed (`find_hive`).
export interface FoundHive {
  // The name hivectl has for the hive, or the one it will get.
  name: string;
  // The address to show, and the one to join the hive at.
  shown: string;
  address: string;
  // The address is without encryption, and whether that is accepted.
  http: boolean;
  accepted: boolean;
  joined: boolean;
  // The name another hive already has, when this one gets another for it.
  name_taken: string | null;
  open_work: number | null;
  description: string | null;
}

// What to know about a hive found by its address before joining it.
export function foundNotes(found: FoundHive, listed: boolean | null): string[] {
  const notes = [];
  if (!listed)
    notes.push(
      "This hive is not listed on the hub. It will give work to an AI agent on this computer, so join it only if you know who runs it.",
    );
  if (found.name_taken !== null)
    notes.push(
      `You already have a hive named ${found.name_taken} at another address, so this one is named ${found.name}.`,
    );
  return notes;
}

// The hive's rules set against the contributor's choice (`check_hive_rules`).
export interface RulesCheck {
  can_start: boolean;
  why: string | null;
  accepted_models: string[];
  accepted_models_are_patterns?: boolean;
  // The hive has no model list in force. Known only from a check with no model.
  any_model?: boolean;
  min_effort: string | null;
}

// The models Forager offers for the chosen AI tool that the hive accepts
// (`offered_models`).
export interface ModelOffer {
  models: string[];
  // false when the hive gave no answer for one or more of them.
  all_answered: boolean;
}

// The value of the Model list's last entry, which reveals the box to type a
// model in. No model name has a space in it.
export const ANOTHER_MODEL = "another model";

// Rust's CheckResult: "Ok", or { Missing: { fix } }.
export type CheckResult = "Ok" | { Missing: { fix: string } };

// The shares of the usage, in percent, the page offers to keep.
const RESERVE_CHOICES = [0, 10, 20, 30, 40, 50];

// The name a hive is shown under: its project name when the hub gives one.
export function hiveTitle(hive: HubHive): string {
  return hive.title?.trim() || hive.name;
}

// One line of plain text about what the hive works on: the description the
// service found (the owner's, or else the repository's), otherwise the
// project name and repository.
export function describeHive(hive: HubHive): string {
  const description = hive.description?.replace(/\s+/g, " ").trim();
  if (description) return description;
  const repository = hive.repository?.trim();
  if (repository) return `${hiveTitle(hive)}, ${repository}`;
  const org = hive.org?.trim();
  return org ? `A hive of ${org}. No description given.` : "No description given.";
}

// Whether a hive can be joined now: an offline one cannot.
export function canJoin(hive: HubHive): boolean {
  return hive.online !== false;
}

// What to say about access, or null when the hive needs none or is joined.
export function accessNote(hive: HubHive): string | null {
  if (!hive.needs_access || hive.joined) return null;
  return "This hive asks contributors to request access on the hub's hive list first. Joining works once the request is approved.";
}

// What to say when joining failed. A hive that has not approved the request
// yet is waiting, not failing: the service's code for that refusal,
// ACCESS_PENDING, says so; the words are presentation and may change in any
// release.
export function joinFailureText(hive: string, error: unknown): string {
  const text = String(error);
  if (errorCode(error) === "ACCESS_PENDING") {
    return `Waiting for ${hive} to approve your request. Joining works once it is approved.`;
  }
  return `Could not join ${hive}: ${text}`;
}

// Whether the service refused a hive because its address is without encryption
// and that is not accepted yet. It says so before anything is sent, with the
// code HTTP_NOT_ACCEPTED.
export function refusedForHttp(failure: unknown): boolean {
  return errorCode(failure) === "HTTP_NOT_ACCEPTED";
}

export function openWorkText(count: number | null): string {
  if (count === null) return "Open work unknown";
  if (count === 0) return "No open work right now";
  if (count === 1) return "1 open task";
  return `${count} open tasks`;
}

// The address joining registers with: the hive's own hub when the listing
// gives one, otherwise the hub it was listed on.
export function joinAddress(hive: HubHive, hub: string): string {
  return hive.hub_url ?? hub;
}

// A hub or hive address's HTTP origin, the way hivectl compares them:
// wss://x/contribute and https://x are the same hive.
export function hubOrigin(address: string): string {
  return address
    .trim()
    .replace(/^wss:\/\//i, "https://")
    .replace(/^ws:\/\//i, "http://")
    .replace(/[?#].*$/, "")
    .replace(/\/+$/, "")
    .replace(/\/contribute$/, "")
    .toLowerCase();
}

// Hub hives in the hub's order, marked joined also when hivectl's own list
// has a profile on that hive's address, whatever the profile is named, so a
// hive added with hivectl since the listing shows as joined. Where several
// listings share one address, the name decides; a profile with no address is
// matched by name alone.
export function markJoined(hives: HubHive[], joined: JoinedHive[], hub: string): HubHive[] {
  const addresses = hives.map((hive) => hubOrigin(joinAddress(hive, hub)));
  return hives.map((hive, i) => {
    const shared = addresses.filter((a) => a === addresses[i]).length > 1;
    const sameHub = joined.filter((j) => j.hub !== "" && hubOrigin(j.hub) === addresses[i]);
    const has =
      sameHub.some((j) => j.name.toLowerCase() === hive.name.toLowerCase()) ||
      (!shared && sameHub.length > 0) ||
      joined.some((j) => j.hub === "" && j.name.toLowerCase() === hive.name.toLowerCase());
    return { ...hive, joined: hive.joined || has };
  });
}

// For each hub hive, whether it is the hive the service has chosen
// (`state.hive`). The chosen hive carries its hivectl profile's name and
// address, so a listing is matched to it the way markJoined matches a
// listing to a profile: by address, whatever the profile is named.
export function chosenHives(
  hives: HubHive[],
  chosen: { hub_url: string; hive_name: string } | null,
  hub: string,
): boolean[] {
  if (chosen === null) return hives.map(() => false);
  const profile = { name: chosen.hive_name, hub: chosen.hub_url, active: false, disabled: false };
  const unmarked = hives.map((hive) => ({ ...hive, joined: false }));
  return markJoined(unmarked, [profile], hub).map((hive) => hive.joined);
}

// The names a hive lists that `tool` takes as a model.
function listedModels(checks: (RulesCheck | null)[], tool: string): string[] {
  const takes = toolInfo(tool).modelName;
  return checks
    .flatMap((check) => (check && !check.accepted_models_are_patterns ? check.accepted_models : []))
    .filter((name) => takes.test(name));
}

// The models in the Model list: those the hive accepts out of the ones
// Forager offers, then those the hive lists by name, then `kept`, the saved
// and the chosen model, which stay in the list whatever the hive says.
export function modelOptions(
  offer: ModelOffer | null,
  checks: (RulesCheck | null)[],
  kept: string[],
  tool = "claude",
): string[] {
  const models = [...(offer?.models ?? []), ...listedModels(checks, tool), ...kept];
  return [...new Set(models.filter((model) => model !== ""))];
}

// What to say about the Model list, or "" when it speaks for itself. `offer`
// is null while the hive is being asked.
export function modelsNote(
  offer: ModelOffer | null,
  checks: (RulesCheck | null)[],
  tool = "claude",
): string {
  const { short: kind, choosesModel } = toolInfo(tool);
  if (choosesModel) return "";
  // The names are the server's own, so Forager has none to ask the hive about.
  if (toolInfo(tool).access?.address)
    return `Choose "Another model…" and type the name your ${kind} server has for the model.`;
  if (offer === null) return `Asking the hive which ${kind} models it accepts…`;
  if (!offer.all_answered)
    return `The hive did not answer for every ${kind} model Forager offers. To use one that is not in the list, choose "Another model…" and type its name.`;
  if (offer.models.length === 0 && listedModels(checks, tool).length === 0)
    return `This hive accepts none of the ${kind} models Forager offers. To use another ${kind} model, choose "Another model…" and type its name.`;
  return "";
}

// A relay added beside the hive's own, and whether Forager runs it.
export interface ToolRelay {
  name: string;
  running: boolean;
}

// The name of `tool` as a kind of relay: "Codex", not "Codex (OpenAI)".
const relayKind = (tool: string): string => toolInfo(tool).label.replace(/ \(.*\)$/, "");

const listed = (names: string[]): string =>
  names.length < 2 ? names.join("") : `${names.slice(0, -1).join(", ")} and ${names.at(-1)}`;

// Why the hive's own relay cannot run `tool`, and the way on, or null when it
// can: hivectl has another tool saved for the hive, and that one wins. `relays`
// are the added relays of the hive that run `tool`. With `changeable`, hivectl
// can change the saved tool, and the buttons beside the text are the ways on.
export function savedToolText(
  hive: JoinedHive | undefined,
  tool: string,
  relays: ToolRelay[] = [],
  changeable = false,
): string | null {
  const saved = hive?.own_tools ?? [];
  if (saved.length === 0 || saved.includes(tool)) return null;
  const kind = relayKind(tool);
  const known = TOOLS.filter(({ name }) => saved.includes(name));
  const names = known.map(({ name }) => relayKind(name)).join(" or ") || saved[0];
  if (changeable) {
    const why = `${names} is saved for this hive, so its relay cannot run ${kind} yet.`;
    return relays.length === 0 ? why : `${why} ${relaysText(relays)}`;
  }
  const why = `This hive is saved in hivectl with ${names}, so its own relay cannot run ${kind}.`;
  if (relays.length === 0) {
    const instead = known.length === 0 ? "" : `, or choose ${names} above`;
    return `${why} Add a relay for ${kind}${instead}.`;
  }
  const instead = known.length === 0 ? "" : ` Or choose ${names} above.`;
  return `${why} ${relaysText(relays)}${instead}`;
}

// Which of `relays` can run the tool, and whether they run.
function relaysText(relays: ToolRelay[]): string {
  const one = relays.length === 1;
  const which = `Your relay${one ? "" : "s"} ${listed(relays.map(({ name }) => name))} can`;
  const running = relays.filter((relay) => relay.running).map(({ name }) => name);
  let next = `: start ${one ? "it" : "one"} on Your relays.`;
  if (running.length > 0) {
    const who = one ? "it" : running.length === relays.length ? "they" : listed(running);
    next = `, and ${who} ${who === "they" || (!one && running.length > 1) ? "are" : "is"} running.`;
  }
  return `${which}${next}`;
}

// The words on the button beside that text, with `relays` as there.
export function savedToolAction(tool: string, relays: ToolRelay[]): string {
  if (relays.length > 0) return "Go to Your relays";
  const kind = relayKind(tool);
  // By how the name is said: "an agy relay", "an llm-d relay".
  const article = /^(agy|llm-d|o)/i.test(kind) ? "an" : "a";
  return `Add ${article} ${kind} relay`;
}

// What to say about a model whose usage Forager cannot read, so that its relay
// takes no tasks, or "".
export function unreadModelText(model: string, tool: string): string {
  return tool === "agy" && model.startsWith("claude-")
    ? "With a Claude model, agy takes no tasks: Forager can read agy's usage only for Gemini models. Choose a Gemini model."
    : "";
}

// The models the hive accepts, without the ones only another tool takes.
function modelsFor(check: RulesCheck, tool?: string): string[] {
  if (tool === undefined || check.accepted_models_are_patterns) return check.accepted_models;
  const others = TOOLS.filter((other) => other.name !== tool);
  const own = check.accepted_models.filter(
    (name) =>
      toolInfo(tool).modelName.test(name) || !others.some(({ modelName }) => modelName.test(name)),
  );
  return own.length > 0 ? own : check.accepted_models;
}

// What the hive accepts, in one line. `withPatterns` is false when the Model
// list already has what a contributor needs from a hive's patterns, most of
// which are for tools Forager does not run.
// With `tool`, names of models only another tool takes are left out, unless
// there are no others.
export function rulesSummary(check: RulesCheck, withPatterns = true, tool?: string): string {
  const hidden = check.accepted_models_are_patterns && !withPatterns;
  const listed = hidden ? "" : modelsFor(check, tool).join(", ");
  const models = check.accepted_models_are_patterns ? `models matching ${listed}` : listed;
  const acceptance = listed
    ? `This hive accepts: ${models}.`
    : check.any_model
      ? "This hive accepts any model."
      : check.can_start
        ? "This hive accepts this setup."
        : "";
  const effort = check.min_effort ? `Minimum effort: ${check.min_effort}.` : "";
  return [acceptance, effort].filter(Boolean).join(" ");
}

// Said while the hive is being asked, in place of a reason why Start is
// unavailable. A wait, not something that is wrong.
export const ASKING_RULES = "Asking the hive about its rules…";
export const ASKING_AGAIN = "Asking the hive again…";

export const isWait = (text: string): boolean => text === ASKING_RULES || text === ASKING_AGAIN;

// Why the start control is unavailable, or null when it may be used. Consent
// comes first: nothing starts before it.
export function startBlockedReason(
  joinedHive: string | null,
  consent: CheckResult,
  check: RulesCheck | null,
  unencrypted = false,
  tool = "claude",
): string | null {
  if (!joinedHive) return "Join a hive first.";
  if (consent !== "Ok") return "Read and agree to the statement about what Forager will do first.";
  if (unencrypted) return "Tick the box above to accept the unencrypted connection first.";
  if (!check && toolInfo(tool).choosesModel) return ASKING_RULES;
  if (!check) return "Choose a model and effort to check them against the hive's rules.";
  if (!check.can_start) return check.why ?? "This hive does not accept this setup.";
  return null;
}

// The role as the service keeps it: trimmed and lower-case, null when the
// box is empty (no role, general work).
export function cleanRole(text: string): string | null {
  const role = text.trim().toLowerCase();
  return role === "" ? null : role;
}

// What to say once a role is saved. A relay that is running keeps the role
// it started with; hivectl does not change a relay that is already up.
export function roleSavedText(role: string | null, relayRunning: boolean): string {
  const saved =
    role === null
      ? "No role: the relay takes general work."
      : `The relay will ask the hive for the role "${role}".`;
  return relayRunning
    ? `${saved} The relay running now keeps its role until it is stopped and started again.`
    : saved;
}

// What to say while a relay runs and the model and effort picked are not the
// ones it was started with, or "" when they are. `running` is null when that is
// not known. hivectl does not change a relay that is already up. Nothing for a
// tool that is given no model, and no effort for one that keeps its own.
export function modelKeptText(
  picked: { model: string; effort: string },
  running: { model: string; effort: string } | null,
  tool = "claude",
): string {
  const { ownEffort } = toolInfo(tool);
  if (picked.model === "") return "";
  if (running && running.model === picked.model && running.effort === picked.effort) return "";
  const own = running ? ` (${running.model}${ownEffort ? "" : `, ${running.effort}`})` : "";
  return `The relay running now keeps its model${ownEffort ? "" : " and effort"}${own} until it is stopped and started again. Start saves your choice for that next start.`;
}

// The shares to choose from: the usual ones, and the saved one in its place
// when it is another, such as one written into the settings file.
export function reserveOptions(saved: number): number[] {
  return [...new Set([...RESERVE_CHOICES, saved])].sort((a, b) => a - b);
}

// What to say once the share is saved. Forager holds a running relay at the
// larger of this share and the one that relay was started with.
export function reserveSavedText(percent: number, relayRunning: boolean): string {
  const saved = `Saved: Forager keeps ${percent}% for you.`;
  return relayRunning
    ? `${saved} The relay running now follows this at once, unless it was started with a higher share: then it keeps that share until it is stopped and started again.`
    : saved;
}

// After how many new tasks a relay may end, for a tool that does not say how
// much is left. 0 is no limit, and the last choice.
const TASK_CHOICES = [1, 3, 5, 10, 20];

// What keeps a relay from using more than the contributor wants, as one row
// with a list: the share it leaves, or how many new tasks it takes.
export interface KeepChoice {
  label: string;
  hint: string;
  values: number[];
  saved: number;
  text: (value: number) => string;
  // The command that saves a value, and its arguments.
  save: (value: number) => [string, Record<string, unknown>];
  savedText: (value: number, relayRunning: boolean) => string;
  failed: string;
}

const AFTER_THE_LAST_TASK =
  "After the last one, the relay still fixes its own pull requests, then stops.";

// What is left of the OpenRouter key's own spending limit, in cents, or null
// when the key has none. Read when the key is saved and when a relay starts.
type KeyCredit = { cents_left: number | null };

function countedTasksHint(tool: string, credit: KeyCredit | undefined): string {
  if (tool !== "openrouter" || credit === undefined) {
    return `${toolInfo(tool).short} does not say how much is left, so Forager counts new tasks, not money. ${AFTER_THE_LAST_TASK} One big task can still use much of your plan or cost a lot. If your provider has a spending limit, set one there too.`;
  }
  const about =
    credit.cents_left === null
      ? "This OpenRouter key has no spending limit. Set one on the key at openrouter.ai; until then Forager only counts new tasks, not money."
      : `$${(credit.cents_left / 100).toFixed(2)} was left of this OpenRouter key's limit at the last check. Once nothing is left, Forager starts no new relay, but a running one goes on. Forager also counts new tasks.`;
  return `${about} ${AFTER_THE_LAST_TASK} One big task can still cost a lot.`;
}

// The one of the two that is for the chosen tool. Null while the service has
// not said what is saved.
export function keepChoice(
  state: {
    tool?: string;
    quota_reserve_percent?: number;
    task_limit?: number;
    openrouter_credit?: KeyCredit;
  } | null,
): KeepChoice | null {
  const limit = state?.task_limit;
  if (limit !== undefined) {
    const tool = toolOf(state);
    const counts = [...new Set([...TASK_CHOICES, limit])].filter((count) => count > 0);
    return {
      label: "Stop after",
      hint: countedTasksHint(tool, state?.openrouter_credit),
      values: [...counts.sort((a, b) => a - b), 0],
      saved: limit,
      text: (count) => (count === 0 ? "No limit" : newTasks(count)),
      save: (count) => ["set_task_limit", { tool, limit: count }],
      savedText: (count, relayRunning) => {
        const running = relayRunning ? " The running relay keeps the limit it has." : "";
        const next = count === 0 ? "has no limit" : `stops after ${newTasks(count)}`;
        return `Saved.${running} The next start ${next}.`;
      },
      failed: "Could not save after how many tasks to stop",
    };
  }
  const share = state?.quota_reserve_percent;
  if (share === undefined) return null;
  return {
    label: "Keep for myself",
    hint: "Forager stops taking tasks when this much of your usage is left. With 0%, it takes tasks until none is left, then waits for your usage to reset.",
    values: reserveOptions(share),
    saved: share,
    text: (percent) => `${percent}%`,
    save: (percent) => ["update_settings", { quotaReservePercent: percent }],
    savedText: reserveSavedText,
    failed: "Could not save what to keep for yourself",
  };
}

// What the Your relays page says of a tool that counts tasks. The number is on
// the pages that show the chosen tool, and this one need not be it.
export function tasksHint(tool: string): string | null {
  const { countsTasks, short } = toolInfo(tool);
  return countsTasks
    ? `${short} does not say how much is left, so each start of this relay stops after a number of new tasks: 3, unless you saved another one for ${short} in Preferences.`
    : null;
}

// What a superseded call to a `latestOnly` function resolves to.
export const STALE: unique symbol = Symbol("stale");

// Wraps `ask` so only the latest call's answer counts: a call still waiting
// when a newer one starts resolves to STALE, whether it succeeds or fails.
export function latestOnly<A extends unknown[], T>(
  ask: (...args: A) => Promise<T>,
): (...args: A) => Promise<T | typeof STALE> {
  let latest = 0;
  return async (...args) => {
    const request = ++latest;
    try {
      const answer = await ask(...args);
      return request === latest ? answer : STALE;
    } catch (err) {
      if (request !== latest) return STALE;
      throw err;
    }
  };
}
