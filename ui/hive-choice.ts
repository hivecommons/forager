// What the choose-hive and consent screens show, kept apart from the page so
// it can be tested without a window.

// A hive on the hub, as `list_hub_hives` sends it.
export interface HubHive {
  name: string;
  description: string | null;
  // null when the hub does not report it: unknown, not zero.
  open_work: number | null;
  hub_url: string | null;
  org?: string | null;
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
  accepted_models_are_patterns?: boolean;
  min_effort: string | null;
}

// Rust's CheckResult: "Ok", or { Missing: { fix } }.
export type CheckResult = "Ok" | { Missing: { fix: string } };

export const EFFORT_LEVELS = ["low", "medium", "high", "xhigh", "max"] as const;

export function describeHive(hive: HubHive): string {
  const description = hive.description?.trim();
  if (description) return description;
  const org = hive.org?.trim();
  return org ? `A hive of ${org}. No description given.` : "No description given.";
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
// has a profile of that name on that hive, so a hive added with hivectl since
// the listing shows as joined, and a namesake on another hub does not.
export function markJoined(hives: HubHive[], joined: JoinedHive[], hub: string): HubHive[] {
  return hives.map((hive) => {
    const address = hubOrigin(joinAddress(hive, hub));
    const has = joined.some(
      (j) => j.name.toLowerCase() === hive.name.toLowerCase() && (j.hub === "" || hubOrigin(j.hub) === address),
    );
    return { ...hive, joined: hive.joined || has };
  });
}

export function rulesSummary(check: RulesCheck): string {
  const listed = check.accepted_models.join(", ");
  const models =
    check.accepted_models.length === 0 ? "any model" : check.accepted_models_are_patterns ? `models matching ${listed}` : listed;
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
