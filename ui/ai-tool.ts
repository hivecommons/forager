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
  /// Whether it uses the GitHub sign-in Forager needs anyway.
  withGitHub?: boolean;
  /// What it is given in Preferences in place of a sign-in.
  access?: ToolAccess;
  /// What the name of one of its models looks like. A hive also lists other
  /// tools' models, and names to read, such as "Claude Opus 5".
  modelName: RegExp;
  /// Whether the name of a model ends in the effort it runs at.
  effortInName?: boolean;
  /// Whether the effort chosen in Forager does not reach it: it keeps the one of
  /// its own setup, so there is none to pick.
  ownEffort?: boolean;
  /// Whether it does not say how much is left: its relays stop after a number
  /// of new tasks.
  countsTasks?: boolean;
  /// Whether it chooses its model and effort itself: then there are none to
  /// pick, and it is given none.
  choosesModel?: boolean;
}

/// The API key, and the address of a server, an AI tool is given.
export interface ToolAccess {
  /// The variable the key is for, and whether the tool works without one.
  key: { name: string; required: boolean };
  /// Whether the contributor gives the address of their own server.
  address: boolean;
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
    note: "agy needs a Google sign-in in a terminal, once for each relay. After Start, the Status page shows how.",
    signIn: null,
    modelName: new RegExp(`^(gemini-\\S+|claude-\\S+-${EFFORT_ALTERNATION})$`),
    effortInName: true,
  },
  {
    name: "bob",
    label: "Bob",
    short: "Bob",
    note: "It uses your Bob API key. Each task uses Bobcoins of your Bob plan or trial.",
    signIn: null,
    access: { key: { name: "BOB_API_KEY", required: true }, address: false },
    // No name is a model for it.
    modelName: /^$/,
    countsTasks: true,
    choosesModel: true,
  },
  {
    name: "cline",
    label: "Cline",
    short: "Cline",
    note: "Cline uses the API key you set up in it on this computer, and needs a model. A sign-in with an account, such as Cline's own or ChatGPT, does not work here. Each task costs money.",
    signIn: "cline auth",
    modelName: /^[a-z0-9][a-z0-9.-]*\/\S+$/i,
    countsTasks: true,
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
    name: "copilot",
    label: "GitHub Copilot",
    short: "Copilot",
    note: "Copilot uses the GitHub account Forager works with, which needs a Copilot plan. Each task uses that plan's allowance or costs money.",
    signIn: null,
    withGitHub: true,
    modelName: /^(claude-[a-z]+-\d+(\.\d+)?|(gpt|gemini)-\S+)$/,
    countsTasks: true,
  },
  {
    name: "goose",
    label: "Goose",
    short: "Goose",
    note: "Goose uses the ChatGPT plan you set up in it on this computer. Each task uses that plan's allowance.",
    signIn: "goose configure",
    modelName: /^(gpt|codex)-\S+$/,
    ownEffort: true,
    countsTasks: true,
  },
  {
    name: "litellm",
    label: "LiteLLM",
    short: "LiteLLM",
    note: "It runs Claude Code through your own LiteLLM server, which needs a model that server knows. Whoever runs the server pays for each task.",
    signIn: null,
    access: { key: { name: "ANTHROPIC_API_KEY", required: false }, address: true },
    modelName: /^\S+$/,
    ownEffort: true,
    countsTasks: true,
  },
  {
    name: "llm-d",
    label: "llm-d",
    short: "llm-d",
    note: "It runs Claude Code through your own llm-d server, which needs a model that server knows. Whoever runs the server pays for each task.",
    signIn: null,
    access: { key: { name: "ANTHROPIC_AUTH_TOKEN", required: false }, address: true },
    modelName: /^\S+$/,
    ownEffort: true,
    countsTasks: true,
  },
  {
    name: "omp",
    label: "Oh My Pi",
    short: "Oh My Pi",
    note: "Oh My Pi uses the plan or account you signed in to in it on this computer, with /login. Each task uses that plan's allowance or costs money.",
    signIn: "omp",
    modelName: /^[a-z0-9][a-z0-9.-]*\/\S+$/i,
    ownEffort: true,
    countsTasks: true,
  },
  {
    name: "openhands",
    label: "OpenHands",
    short: "OpenHands",
    note: "OpenHands uses the provider and API key you set up in it on this computer. Choose a model of that provider. Each task costs money.",
    signIn: "openhands",
    modelName: /^[a-z0-9][a-z0-9_.-]*\/\S+$/i,
    ownEffort: true,
    countsTasks: true,
  },
  {
    name: "openrouter",
    label: "OpenRouter",
    short: "OpenRouter",
    note: "It runs Claude Code through your OpenRouter account, and needs a model. OpenRouter charges you for each task.",
    signIn: null,
    access: { key: { name: "ANTHROPIC_API_KEY", required: true }, address: false },
    modelName: /^[a-z0-9@~][a-z0-9.-]*\/\S+$/i,
    ownEffort: true,
    countsTasks: true,
  },
  {
    name: "pi",
    label: "Pi",
    short: "Pi",
    note: "Pi uses the provider you signed in to on this computer, and needs a model. Its container shares this computer's network.",
    signIn: "pi",
    modelName: /^[a-z0-9][a-z0-9.-]*\/\S+$/i,
    ownEffort: true,
    countsTasks: true,
  },
  {
    name: "vllm",
    label: "vLLM",
    short: "vLLM",
    note: "It runs Claude Code through your own vLLM server, which needs a model that server knows. Whoever runs the server pays for each task.",
    signIn: null,
    access: { key: { name: "ANTHROPIC_AUTH_TOKEN", required: false }, address: true },
    modelName: /^\S+$/,
    ownEffort: true,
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

/// The keys and addresses the service has saved, in its state.
export interface AccessState {
  tool?: string;
  /// The variables a key is saved for, by AI tool. Never the keys.
  tool_keys?: Record<string, string[]>;
  tool_addresses?: Record<string, string>;
}

/// Whether a key is saved for the tool of `state`.
export function keySaved(state: AccessState | null): boolean {
  const name = toolInfo(toolOf(state)).access?.key.name;
  return name !== undefined && (state?.tool_keys?.[toolOf(state)] ?? []).includes(name);
}

/// What the tool of `state` still has to be given in Preferences before a
/// start, in a sentence. Null when there is nothing.
export function missingAccess(state: AccessState | null): string | null {
  const { access, short } = toolInfo(toolOf(state));
  const missing = [
    access?.address && !state?.tool_addresses?.[toolOf(state)] ? "the address of your server" : "",
    access?.key.required && !keySaved(state) ? "an API key" : "",
  ].filter(Boolean);
  return missing.length === 0
    ? null
    : `${short} needs ${missing.join(" and ")} before it can start.`;
}

/// What the pages with the AI tool list read of the service's state.
export interface ToolState {
  tool?: string;
  hive?: { hive_name: string } | null;
  relay: { status?: unknown } | null;
  // The hive's own relay, by the hive's name, and each relay beside it.
  relays?: { name: string }[];
  // The AI tool the chosen hive has of its own.
  hive_tool?: string;
  // The one of every other hive, with what is chosen for it. A service from
  // before a hive could have its own does not send it.
  defaults?: { tool: string; model: { model: string; effort: string }; task_limit?: number };
}

/// `state` as the pages for every hive show it: with the default AI tool, and
/// what is chosen for it, in place of the chosen hive's.
export function withDefaults<T extends ToolState>(state: T): T {
  if (state.defaults === undefined) return state;
  const { tool, model, task_limit } = state.defaults;
  return { ...state, tool, default_model: model, task_limit };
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

/// [`toolLock`] for the default AI tool, which a hive with its own does not use.
export function defaultToolLock(state: ToolState | null): string | null {
  return state?.hive_tool === undefined ? toolLock(state) : null;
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

/// Show the page's boxes for a model and an effort, or for a `tool` that
/// chooses them itself the line that says so. No box for an effort that does not
/// reach the tool. Says whether there is a model to choose.
export function showModelChoice(tool: string): boolean {
  const { choosesModel = false, ownEffort = false, short } = toolInfo(tool);
  for (const part of document.querySelectorAll<HTMLElement>("[data-model-choice]"))
    part.hidden = choosesModel;
  for (const part of document.querySelectorAll<HTMLElement>("[data-effort]"))
    part.hidden = choosesModel || ownEffort;
  const line = document.getElementById("model-itself") as HTMLElement;
  line.hidden = !choosesModel;
  for (const name of line.querySelectorAll("[data-tool]")) name.textContent = short;
  return !choosesModel;
}

/// Say in `box` what the tool of `state` needs, with the command that signs in
/// to it, if there is one, or a link to its boxes in Preferences while a key or
/// an address is missing there. Left alone while nothing of that changes.
export function showToolNote(box: HTMLElement, state: AccessState | null): void {
  const { name, note, signIn } = toolInfo(toolOf(state));
  const missing = missingAccess(state);
  box.hidden = note === null;
  const shown = `${name} ${missing ?? ""}`;
  if (box.dataset.shown === shown) return;
  box.dataset.shown = shown;
  const line = (text: string) =>
    Object.assign(document.createElement("p"), { className: "row-desc", textContent: text });
  box.replaceChildren(line(note ?? ""));
  // The Preferences page has the boxes themselves.
  if (missing !== null && document.getElementById("tool-key") === null) {
    const needed = line(`${missing} `);
    needed.className = "row-desc text-danger";
    const link = document.createElement("a");
    link.href = `preferences.html#${name}`;
    link.textContent = "Enter it in Preferences";
    needed.append(link);
    box.append(needed);
  }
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
