// Setup check results as the app sends them, and how the first-run screen
// reads them.

// Rust's CheckResult: "Ok", or { Missing: { fix } }.
export type CheckResult = "Ok" | { Missing: { fix: string } };

export interface SetupChecks {
  container_runtime: CheckResult;
  hivectl: CheckResult;
  github_signin: CheckResult;
  claude_signin: CheckResult;
  consent: CheckResult;
}

// Consent is handled on its own screen when joining a hive.
export type CheckName = Exclude<keyof SetupChecks, "consent">;

export const CHECK_ORDER: CheckName[] = [
  "container_runtime",
  "hivectl",
  "github_signin",
  "claude_signin",
];

export const CHECK_LABELS: Record<CheckName, string> = {
  container_runtime: "Container Runtime",
  hivectl: "hivectl",
  github_signin: "GitHub Sign-In",
  claude_signin: "Claude Code Sign-In",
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
