// What the choose-hive and consent screens show, kept apart from the page so
// it can be tested without a window.

// A hive on the hub, as `list_hub_hives` sends it.
export interface HubHive {
  name: string;
  description: string | null;
  open_work: number;
  hub_url: string | null;
  joined: boolean;
}

// A hive hivectl has a profile for, as `joined_hives` sends it.
export interface JoinedHive {
  name: string;
  hub: string;
  active: boolean;
  disabled: boolean;
}

// The hive's rules set against the contributor's choice (`check_hive_rules`).
export interface RulesCheck {
  can_start: boolean;
  why: string | null;
  accepted_models: string[];
  min_effort: string | null;
}

// Rust's CheckResult: "Ok", or { Missing: { fix } }.
export type CheckResult = "Ok" | { Missing: { fix: string } };

export const EFFORT_LEVELS = ["low", "medium", "high", "xhigh", "max"] as const;

export function describeHive(hive: HubHive): string {
  const description = hive.description?.trim();
  return description ? description : "No description given.";
}

export function openWorkText(count: number): string {
  if (count === 0) return "No open work right now";
  if (count === 1) return "1 open task";
  return `${count} open tasks`;
}

// The address joining registers with: the hive's own hub when the listing
// gives one, otherwise the hub it was listed on.
export function joinAddress(hive: HubHive, hub: string): string {
  return hive.hub_url ?? hub;
}

// Hub hives in the hub's order, marked joined also when hivectl's own list
// has them, so a hive added with hivectl since the listing shows as joined.
export function markJoined(hives: HubHive[], joined: JoinedHive[]): HubHive[] {
  const names = new Set(joined.map((j) => j.name.toLowerCase()));
  return hives.map((hive) => ({ ...hive, joined: hive.joined || names.has(hive.name.toLowerCase()) }));
}

export function rulesSummary(check: RulesCheck): string {
  const models = check.accepted_models.length > 0 ? check.accepted_models.join(", ") : "any model";
  const effort = check.min_effort ?? "any";
  return `This hive accepts: ${models}. Minimum effort: ${effort}.`;
}

// Why the start control is unavailable, or null when it may be used. Consent
// comes first: nothing starts before it.
export function startBlockedReason(
  joinedHive: string | null,
  consent: CheckResult,
  check: RulesCheck | null,
): string | null {
  if (!joinedHive) return "Join a hive first.";
  if (consent !== "Ok") return "Read and agree to the statement about what Forager will do first.";
  if (!check) return "Choose a model and effort to check them against the hive's rules.";
  if (!check.can_start) return check.why ?? "This hive does not accept this setup.";
  return null;
}
