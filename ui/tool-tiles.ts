// The AI tool tiles of the Hives page: one tile for each tool, in a grid, in
// place of a list. The tool of `TOOLS` each tile stands for, its logo and the
// small line under its name are here; what choosing one changes is the page's.
import { TOOLS, toolInfo } from "./ai-tool.ts";
import { TOOL_ICONS } from "./tool-icons.ts";

/// How a tool is named in its tile, and the small line under the name.
export const TILES: Readonly<Record<string, { name: string; line: string }>> = {
  claude: { name: "Claude Code", line: "Anthropic" },
  agy: { name: "Antigravity", line: "Google (unconfined)" },
  bob: { name: "Bob", line: "IBM" },
  cline: { name: "Cline", line: "bounded CLI worker" },
  codex: { name: "Codex", line: "OpenAI" },
  copilot: { name: "GitHub Copilot", line: "GitHub" },
  goose: { name: "Goose", line: "Block (Ollama)" },
  litellm: { name: "LiteLLM", line: "your proxy" },
  "llm-d": { name: "llm-d", line: "self-hosted" },
  omp: { name: "Oh My Pi", line: "omp" },
  openhands: { name: "OpenHands", line: "new, experimental" },
  openrouter: { name: "OpenRouter", line: "your key" },
  pi: { name: "Pi", line: "pi.dev" },
  vllm: { name: "vLLM", line: "self-hosted" },
};

/// What the tiles show.
export interface TileChoice {
  /// The tool whose tile is the chosen one. With a `defaultTool`, "" is the
  /// tile of the default.
  chosen: string;
  /// The person's default tool, which comes first. Undefined for a service
  /// that has one tool for every hive: then there is no such tile.
  defaultTool?: string;
  /// Whether the choice cannot be changed now.
  locked: boolean;
}

/// The tools in the order of the tiles: the default first, then the others by
/// name. The default is "" in the list, so that choosing it makes the hive
/// follow the default.
export function tileOrder(defaultTool: string | undefined): string[] {
  const named = (name: string) => TILES[name]?.name ?? toolInfo(name).label;
  const others = TOOLS.map((tool) => tool.name)
    .filter((name) => name !== defaultTool)
    .sort((a, b) => named(a).localeCompare(named(b), "en", { sensitivity: "base" }));
  return defaultTool === undefined ? others : ["", ...others];
}

function buildTile(value: string, tool: string): HTMLButtonElement {
  const { name, line } = TILES[tool] ?? { name: toolInfo(tool).label, line: "" };
  const make = (tag: string, className: string, text?: string) =>
    Object.assign(document.createElement(tag), {
      className,
      ...(text ? { textContent: text } : {}),
    });
  const button = make("button", "tool-tile") as HTMLButtonElement;
  button.type = "button";
  button.setAttribute("role", "radio");
  button.dataset.tool = value;
  button.dataset.for = tool;
  const logo = make("span", "tool-tile-logo");
  logo.setAttribute("aria-hidden", "true");
  logo.innerHTML = TOOL_ICONS[tool] ?? "";
  const text = make("span", "tool-tile-text");
  text.append(make("span", "tool-tile-name", name), make("span", "tool-tile-line"));
  button.append(logo, text);
  return button;
}

/// Fill `group` with the tiles and show the chosen one. The tiles are made
/// once and changed in place after, so that a tile with the focus keeps it
/// while the page asks the service again.
export function showToolTiles(group: HTMLElement, choice: TileChoice): void {
  const order = tileOrder(choice.defaultTool);
  if (group.dataset.order !== order.join()) {
    group.dataset.order = order.join();
    // A tile is used again only when it is for the same tool: the default's
    // tile has the value "" whichever tool the default is, so a new default
    // needs a new tile, and a tile that left the order is taken away.
    const have = new Map(
      [...group.querySelectorAll<HTMLButtonElement>(".tool-tile")].map((b) => [b.dataset.tool, b]),
    );
    const kept = new Set<HTMLButtonElement>();
    for (const value of order) {
      const tool = value === "" ? choice.defaultTool! : value;
      const old = have.get(value);
      const tile = old?.dataset.for === tool ? old : buildTile(value, tool);
      kept.add(tile);
      group.append(tile);
    }
    for (const tile of have.values()) if (!kept.has(tile)) tile.remove();
  }
  const tiles = [...group.querySelectorAll<HTMLButtonElement>(".tool-tile")];
  // The default tile also stands for a hive whose own tool is the default.
  const chosen =
    choice.defaultTool !== undefined && choice.chosen === choice.defaultTool ? "" : choice.chosen;
  const first = tiles.some((tile) => tile.dataset.tool === chosen)
    ? chosen
    : tiles[0]?.dataset.tool;
  for (const tile of tiles) {
    const value = tile.dataset.tool ?? "";
    const on = value === first;
    tile.setAttribute("aria-checked", String(on));
    tile.tabIndex = on ? 0 : -1;
    tile.disabled = choice.locked;
    const tool = value === "" ? choice.defaultTool! : value;
    tile.querySelector(".tool-tile-line")!.textContent =
      value === "" ? "Your default" : (TILES[tool]?.line ?? "");
  }
  group.toggleAttribute("aria-disabled", choice.locked);
}

/// Call `pick` with the tool of a tile when it is pressed, or reached with the
/// arrow keys, as the buttons of a radio group are.
export function onToolPick(group: HTMLElement, pick: (tool: string) => void): void {
  group.addEventListener("click", (event) => {
    const tile = (event.target as HTMLElement).closest<HTMLButtonElement>(".tool-tile");
    if (tile === null || tile.disabled || tile.getAttribute("aria-checked") === "true") return;
    pick(tile.dataset.tool ?? "");
  });
  group.addEventListener("keydown", (event) => {
    const step = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[event.key];
    const tiles = [...group.querySelectorAll<HTMLButtonElement>(".tool-tile")];
    const at = tiles.indexOf(document.activeElement as HTMLButtonElement);
    if (step === undefined || at < 0 || tiles[at].disabled) return;
    event.preventDefault();
    const next = tiles[(at + step + tiles.length) % tiles.length];
    next.focus();
    next.click();
  });
}
