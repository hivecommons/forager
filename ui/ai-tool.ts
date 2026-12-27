// The AI tools Forager can lend: the one list every page with an AI tool or a
// Model list reads, and what those pages show for the chosen tool. The service
// has its own entry for each tool, in crates/forager-core/src/tools.rs.
import { controlCommand } from "./session-command.ts";

// The reasoning-effort levels, lowest first.
export const EFFORT_LEVELS = ["low", "medium", "high", "xhigh", "max"] as const;

// The effort levels as a regex alternation, for the end of an agy model's
// name. The Model list filter and the effort-in-name detection both build on
// it, so a new level in EFFORT_LEVELS reaches every place that reads it.
export const EFFORT_ALTERNATION = `(${EFFORT_LEVELS.join("|")})`;

export interface AiTool {
  /// The service's name for it.
  name: string;
  /// Its name in the AI tool list.
  label: string;
  /// Its name in a sentence about its models or its sign-in.
  short: string;
  /// What choosing it brings, in a line under the list. Null when there is
  /// nothing to say.
  note: string | null;
  /// The command that signs in to it on this computer, if that is the way.
  signIn: string | null;
  /// What the name of one of its models looks like. A hive also lists other
  /// tools' models, and names to read, such as "Claude Opus 5".
  modelName: RegExp;
  /// Whether the name of a model ends in the effort it runs at.
  effortInName?: boolean;
  /// Whether it does not say how much is left: its relays stop after a number
  /// of new tasks.
  countsTasks?: boolean;
}

/// Claude Code first, then in the order of the labels.
export const TOOLS: readonly AiTool[] = [
  {
    name: "claude",
    label: "Claude Code",
    short: "Claude",
    note: null,
    signIn: null,
    modelName: /^claude-\S+$/,
  },
  {
    name: "agy",
    label: "agy (Google Antigravity)",
    short: "agy",
    note: "agy needs a Google sign-in, once, in a terminal. After Start, the Status page shows how.",
    signIn: null,
    modelName: new RegExp(`^(gemini-\\S+|claude-\\S+-${EFFORT_ALTERNATION})$`),
    effortInName: true,
  },
  {
    name: "codex",
    label: "Codex (OpenAI)",
    short: "Codex",
    note: "Codex uses your ChatGPT sign-in on this computer.",
    signIn: "codex login --device-auth",
    modelName: /^(gpt|codex)-\S+$/,
  },
  {
    name: "pi",
    label: "Pi",
    short: "Pi",
    note: "Pi uses the provider you signed in to on this computer, and needs a model. Its container shares this computer's network.",
    signIn: "pi",
    modelName: /^[a-z0-9][a-z0-9.-]*\/\S+$/i,
    countsTasks: true,
  },
];

/// The entry of the tool called `name`. One this window does not know is shown
/// as Claude Code, the first.
export function toolInfo(name: string): AiTool {
  return TOOLS.find((tool) => tool.name === name) ?? TOOLS[0];
}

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

/// Say in `box` what the tool of `state` needs, with the command that signs in
/// to it, if there is one. Left alone while the tool stays the same.
export function showToolNote(box: HTMLElement, state: { tool?: string } | null): void {
  const { name, note, signIn } = toolInfo(toolOf(state));
  box.hidden = note === null;
  if (box.dataset.tool === name) return;
  box.dataset.tool = name;
  const line = (text: string) =>
    Object.assign(document.createElement("p"), { className: "row-desc", textContent: text });
  box.replaceChildren(line(note ?? ""));
  if (signIn === null) return;
  const code = Object.assign(document.createElement("code"), { textContent: signIn });
  const copy = Object.assign(document.createElement("button"), {
    className: "btn",
    type: "button",
    textContent: "Copy",
  });
  const command = Object.assign(document.createElement("div"), { className: "command" });
  command.append(code, copy);
  const copied = line("");
  copied.setAttribute("role", "status");
  // Copy the command, or select it where the clipboard cannot be written.
  copy.addEventListener("click", async () => {
    try {
      await navigator.clipboard.writeText(signIn);
      copied.textContent = "Copied.";
    } catch {
      window.getSelection()?.selectAllChildren(code);
      copied.textContent = "The command is selected: press Ctrl+C to copy it.";
    }
  });
  box.append(line("Sign in once in a terminal, then come back:"), command, copied);
}

/// The effort an agy model runs at, which is the end of its name: "high" for
/// "gemini-helium-high". Null when the name does not say it, and for every
/// other tool. Built on EFFORT_ALTERNATION, so it stays in step with the
/// effort levels.
const EFFORT_IN_NAME = new RegExp(`-${EFFORT_ALTERNATION}$`);

export function effortInName(tool: string, model: string): string | null {
  return toolInfo(tool).effortInName ? (EFFORT_IN_NAME.exec(model)?.[1] ?? null) : null;
}

/// The command that opens the running relay of `hive` in a terminal, where agy
/// asks for the Google sign-in. `isolation` is the runtime the relay reports.
export function signInCommand(hive: string, isolation: string): string {
  return controlCommand(hive, isolation);
}
