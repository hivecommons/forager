// The AI tools Forager can lend, and the one-time Google sign-in of agy. Kept
// free of the DOM for tests.
import { EFFORT_ALTERNATION } from "./hive-choice.ts";
import { controlCommand } from "./session-command.ts";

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

/// What the pages with the AI tool list read of the service's state.
export interface ToolState {
  tool?: string;
  hive?: { hive_name: string } | null;
  relay: { status?: unknown } | null;
  // The hive's own relay, by the hive's name, and each relay beside it.
  relays?: { name: string }[];
}

/// Why the AI tool cannot be changed: a relay runs, the hive's own or one
/// beside it, and it keeps its tool. Null when none does.
export function toolLock(state: ToolState | null): string | null {
  if (state === null) return null;
  // This stops the relays beside it too.
  if (state.relay !== null && state.relay.status !== "stopped")
    return "To change the AI tool, stop contributing first, on the Status page.";
  return (state.relays ?? []).some((row) => row.name !== state.hive?.hive_name)
    ? "To change the AI tool, stop your other relays first, on the Your relays page."
    : null;
}

/// Fill the AI tool list and show the tool of `state`. The list is disabled
/// while the tool is `locked`.
export function showTool(
  select: HTMLSelectElement,
  state: { tool?: string } | null,
  locked: boolean,
): void {
  if (select.options.length === 0)
    for (const { name, label } of TOOLS)
      select.append(Object.assign(document.createElement("option"), { value: name, text: label }));
  select.value = toolOf(state);
  select.disabled = state === null || locked;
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
  return controlCommand(hive, isolation);
}
