// The AI tools Forager can lend, and the one-time Google sign-in of agy. Kept
// free of the DOM for tests.
import { EFFORT_ALTERNATION } from "./hive-choice.ts";

/// The tools by the names the service has for them, with what a contributor
/// calls them.
export const TOOLS = [
  { name: "claude", label: "Claude Code" },
  { name: "agy", label: "agy (Google Antigravity)" },
] as const;

/// The chosen tool in the service's state: Claude Code when it names none.
export function toolOf(state: { tool?: string } | null): string {
  return state?.tool ?? "claude";
}

/// Fill the AI tool list and show the tool of `state`. While a relay runs it
/// keeps its tool, so the list is disabled.
export function showTool(
  select: HTMLSelectElement,
  state: { tool?: string } | null,
  relayRunning: boolean,
): void {
  if (select.options.length === 0)
    for (const { name, label } of TOOLS)
      select.append(Object.assign(document.createElement("option"), { value: name, text: label }));
  select.value = toolOf(state);
  select.disabled = state === null || relayRunning;
}

/// The effort an agy model runs at, which is the end of its name: "high" for
/// "gemini-helium-high". Null when the name does not say it, and for every
/// other tool. Built on EFFORT_ALTERNATION, so it stays in step with the
/// effort levels.
const EFFORT_IN_NAME = new RegExp(`-${EFFORT_ALTERNATION}$`);

export function effortInName(tool: string, model: string): string | null {
  return tool === "agy" ? (EFFORT_IN_NAME.exec(model)?.[1] ?? null) : null;
}

/// The command that opens the running relay of `hive` in a terminal, where agy
/// asks for the Google sign-in. `isolation` is the runtime the relay reports.
export function signInCommand(hive: string, isolation: string): string {
  const runtime = isolation === "docker" ? "docker" : "podman";
  return `${runtime} exec -it hive-contributor-${hive.toLowerCase()} tmux attach -t contributor`;
}
