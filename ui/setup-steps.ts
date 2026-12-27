// The Welcome page's checks as steps: which one is open, what the others wait
// for, and the line beside Continue. Kept apart from the page so it can be
// tested without a window.

import { CHECK_LABELS, CHECK_ORDER, checksFor } from "./setup-checks.ts";
import type { CheckName, SetupChecks } from "./setup-checks.ts";

type Checks = Pick<SetupChecks, CheckName>;

// What helps with a check that fails, as `run_setup_checks_cmd` sends it.
export interface Help {
  // The step in a few words.
  todo: string;
  command: string | null;
  note: string | null;
  link: string | null;
}

export type SetupHelp = Partial<Record<CheckName, Help | null>>;

// The pages the steps link to. The service sends only a name, so an address
// never comes from outside this file.
export const LINKS: Record<string, { text: string; address: string }> = {
  podman_install: {
    text: "Other systems",
    address: "https://podman.io/docs/installation",
  },
  podman_ids: {
    text: "How to add them",
    address: "https://github.com/containers/podman/blob/main/docs/tutorials/rootless_tutorial.md",
  },
  podman_errors: {
    text: "Help with Podman errors",
    address: "https://github.com/containers/podman/blob/main/troubleshooting.md",
  },
  hivectl_yourself: {
    text: "Install it yourself",
    address:
      "https://github.com/hivecommons/forager/blob/main/docs/using-forager.md#what-forager-needs-on-the-host",
  },
  hivectl_install: {
    text: "How to get hivectl",
    address:
      "https://github.com/hivecommons/forager/blob/main/docs/using-forager.md#what-forager-needs-on-the-host",
  },
  claude_install: {
    text: "Read about installing Claude Code",
    address: "https://code.claude.com/docs/en/setup",
  },
  github_signup: { text: "Create one for free", address: "https://github.com/signup" },
};

// The words of a link. Without a command, "Other systems" would have nothing
// to be other than.
export function linkText(help: Help): string {
  if (help.link === "podman_install" && help.command === null) return "How to install Podman";
  return LINKS[help.link ?? ""]?.text ?? "";
}

export interface Step {
  // "failing" is the one step to do now.
  state: "ready" | "failing" | "waiting";
  status: string;
}

// The steps for `tool`. Only the first one that fails is open; the ones
// after it say what they wait for.
export function setupSteps(checks: Checks, tool = "claude"): Partial<Record<CheckName, Step>> {
  const steps: Partial<Record<CheckName, Step>> = {};
  let open: CheckName | null = null;
  for (const name of checksFor(tool)) {
    if (checks[name] === "Ok") {
      steps[name] = { state: "ready", status: name.endsWith("_signin") ? "Signed in" : "Ready" };
    } else if (open === null) {
      open = name;
      steps[name] = {
        state: "failing",
        status: name === CHECK_ORDER[0] ? "Do this first" : "Do this now",
      };
    } else {
      const needsHivectl = name.endsWith("_signin") && checks.hivectl !== "Ok";
      steps[name] = { state: "waiting", status: needsHivectl ? "After hivectl" : "Next" };
    }
  }
  return steps;
}

// The step of Claude Code's sign-in below those for `tool`, for a hive or a
// relay that uses Claude Code. It does not hold Continue back.
export function claudeStep(checks: Checks, tool: string): Step {
  if (checks.claude_signin === "Ok") return { state: "ready", status: "Signed in" };
  if (checks.hivectl !== "Ok") return { state: "waiting", status: "After hivectl" };
  return checksFor(tool).some((name) => checks[name] !== "Ok")
    ? { state: "waiting", status: "Next" }
    : { state: "failing", status: "Not signed in" };
}

// The line beside Continue. `doing` replaces what the step is while the
// contributor is in the middle of it.
export function continueNote(
  checks: Checks,
  help: SetupHelp,
  tool = "claude",
  doing?: string,
): string {
  const failing = checksFor(tool).filter((name) => checks[name] !== "Ok");
  if (failing.length === 0) return "All checks passed. Click Continue to proceed.";
  const [name] = failing;
  const last = CHECK_ORDER.length - 1;
  const number = CHECK_ORDER.indexOf(name);
  if (doing === undefined && failing.length === 1 && number !== last)
    return `One step left: ${CHECK_LABELS[name].replace("Container", "container")}.`;
  const what = doing ?? help[name]?.todo ?? CHECK_LABELS[name];
  return `Step ${number + 1} of ${CHECK_ORDER.length}: ${what}.`;
}
