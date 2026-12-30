// The AI tool as a page shows it: tiles on the Hives page, a list on the
// others. These work on whichever page is open.
import { expect } from "@playwright/test";
import type { Page } from "@playwright/test";

/// The name on the tile of each tool.
export const TILE_NAME: Record<string, string> = {
  claude: "Claude Code",
  agy: "Antigravity",
  bob: "Bob",
  cline: "Cline",
  codex: "Codex",
  copilot: "GitHub Copilot",
  goose: "Goose",
  litellm: "LiteLLM",
  "llm-d": "llm-d",
  omp: "Oh My Pi",
  openhands: "OpenHands",
  openrouter: "OpenRouter",
  pi: "Pi",
  vllm: "vLLM",
};

export const onTiles = (page: Page): boolean =>
  new URL(page.url()).pathname.includes("choose-hive");

const list = (page: Page) => page.getByLabel("AI tool", { exact: true });
const tiles = (page: Page) => page.getByRole("radiogroup", { name: /^AI tool/ });

// A tile's name for a screen reader has its small line too, so a tile is found
// by the name that it shows.
const tile = (page: Page, name: string) =>
  tiles(page)
    .getByRole("radio")
    .filter({
      has: page.locator(".tool-tile-name", { hasText: new RegExp(`^${TILE_NAME[name]}$`) }),
    });

/// Choose the tool called `name` (the service's name for it).
export async function pickTool(page: Page, name: string): Promise<void> {
  if (onTiles(page)) await tile(page, name).click();
  else await list(page).selectOption(name);
}

/// The tool called `name` is the chosen one.
export async function expectTool(page: Page, name: string): Promise<void> {
  if (onTiles(page))
    await expect(tiles(page).getByRole("radio", { checked: true })).toContainText(TILE_NAME[name]);
  else await expect(list(page)).toHaveValue(name);
}

/// The tool can (or cannot) be changed now.
export async function expectToolEnabled(page: Page, enabled: boolean): Promise<void> {
  if (!onTiles(page)) {
    await (enabled ? expect(list(page)).toBeEnabled() : expect(list(page)).toBeDisabled());
    return;
  }
  const radios = tiles(page).getByRole("radio");
  for (const radio of await radios.all())
    await (enabled ? expect(radio).toBeEnabled() : expect(radio).toBeDisabled());
}
