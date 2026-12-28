// Setup check results as the app sends them, and how the first-run screen
// reads them.
import { toolOf } from "./ai-tool.ts";
import type { ToolState } from "./ai-tool.ts";
import type { JoinedHive } from "./hive-choice.ts";

// Rust's CheckResult: "Ok", or { Missing: { fix } }.
export type CheckResult = "Ok" | { Missing: { fix: string } };

export interface SetupChecks {
  container_runtime: CheckResult;
  hivectl: CheckResult;
  github_signin: CheckResult;
  claude_signin: CheckResult;
  consent: CheckResult;
}

// Consent is handled on its own screen, after Welcome.
export type CheckName = Exclude<keyof SetupChecks, "consent">;

export const CHECK_ORDER: CheckName[] = [
  "container_runtime",
  "hivectl",
  "github_signin",
  "claude_signin",
];

export const CHECK_LABELS: Record<CheckName, string> = {
  container_runtime: "Container runtime",
  hivectl: "hivectl",
  github_signin: "GitHub sign-in",
  claude_signin: "Claude Code sign-in",
};

export function fixHint(result: CheckResult): string | undefined {
  return result === "Ok" ? undefined : result.Missing.fix;
}

// The checks that count for `tool`. Claude Code's sign-in is only needed to
// lend Claude Code; agy is signed in inside the relay's container, which there
// is none of before the first Start.
export function checksFor(tool: string): CheckName[] {
  return CHECK_ORDER.filter((name) => name !== "claude_signin" || tool === "claude");
}

export function failingChecks(checks: Pick<SetupChecks, CheckName>, tool = "claude"): CheckName[] {
  return checksFor(tool).filter((name) => checks[name] !== "Ok");
}

/// What needs Claude Code's sign-in although `state` has another default AI
/// tool: the chosen hive with a tool of its own, or else a relay added beside
/// it, which only hivectl's list `hives` has the tool of. Null when nothing does.
export function claudeFor(
  state: ToolState | null,
  hives: JoinedHive[] | null,
): { kind: "hive" | "relay"; name: string } | null {
  const hive = state?.hive?.hive_name;
  if (hive === undefined || toolOf(state) === "claude") return null;
  if (state?.hive_tool === "claude") return { kind: "hive", name: hive };
  const relay = claudeRelay(state, hives);
  return relay === undefined ? null : { kind: "relay", name: relay };
}

/// Who needs Claude Code's sign-in when it is the default AI tool, and the
/// chosen hive has another one of its own and does not: a relay added beside
/// it, or else the hives that follow the default. Null in every other case.
export function claudeForOthers(
  state: ToolState | null,
  hives: JoinedHive[] | null,
): string | null {
  const own = state?.hive_tool ?? "claude";
  if (toolOf(state) !== "claude" || own === "claude") return null;
  return claudeRelay(state, hives) ?? "other hives";
}

function claudeRelay(state: ToolState | null, hives: JoinedHive[] | null): string | undefined {
  const relays = hives?.find(({ name }) => name === state?.hive?.hive_name)?.relay_tools ?? {};
  return Object.keys(relays).find((name) => relays[name] === "claude");
}
