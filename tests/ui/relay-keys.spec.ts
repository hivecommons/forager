import { expect, test } from "./scripted-service.ts";
import type { Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

// The API key and the address of the AI tool of a relay added beside the
// hive's own, in Preferences, and the links that lead there.

const KEY = "made-up-key-0123456789";
const NONE = { model: "", effort: "" };
// The AI tools that need one of the two, and the box that is filled in first.
const TOOLS = [
  ["bob", "Bob API key"],
  ["litellm", "LiteLLM address"],
  ["llm-d", "llm-d address"],
  ["openrouter", "OpenRouter API key"],
  ["vllm", "vLLM address"],
];
const NAMES: Record<string, string> = {
  bob: "BOB_API_KEY",
  litellm: "ANTHROPIC_API_KEY",
  "llm-d": "ANTHROPIC_AUTH_TOKEN",
  openrouter: "ANTHROPIC_API_KEY",
  vllm: "ANTHROPIC_AUTH_TOKEN",
};

const state = {
  mode: "Idle",
  reason: null,
  relay: null,
  task: null,
  quota: null,
  hive: { hub_url: "https://bees.example", hive_name: "bees" },
  tool: "claude",
  defaults: { tool: "claude", model: NONE },
  default_model: NONE,
  relay_model: null,
  relay_role: null,
  relay_tools: { docs: "vllm", scan: "openrouter" },
  setup: { consent: "Ok" },
};
const relays = (relay_tools: Record<string, string>) => [
  {
    name: "bees",
    hub: "https://bees.example",
    active: true,
    disabled: false,
    relays: Object.keys(relay_tools),
    relay_tools,
  },
];
// hivectl has one name for OpenRouter and the servers of one's own.
const TWO = relays({ docs: "openrouter", scan: "openrouter" });

// A page with a scripted service that keeps keys and addresses by tool, as the
// real one does. The calls that change something are in `window.saves`. Without
// `hives`, hivectl does not answer.
const open = async (page: Page, url: string, now: object, hives: object[] | null = TWO) => {
  await page.addInitScript(
    ({ now, hives }) => {
      let state = now as Record<string, any>;
      const saves: unknown[] = [];
      const run = (command: string, args: Record<string, string>) => {
        switch (command) {
          case "get_state":
            return state;
          case "set_tool_key":
          case "remove_tool_key": {
            saves.push([command, args]);
            const names = command === "set_tool_key" ? [args.name] : [];
            return (state = { ...state, tool_keys: { ...state.tool_keys, [args.tool]: names } });
          }
          case "set_tool_address": {
            saves.push([command, args]);
            const saved = { ...state.tool_addresses, [args.tool]: args.address };
            return (state = { ...state, tool_addresses: saved });
          }
          case "set_tool": {
            const defaults = { ...state.defaults, tool: args.tool };
            return (state = { ...state, tool: args.tool, defaults });
          }
          case "joined_hives":
            if (hives === null) throw "hivectl did not answer";
            return hives;
          case "offered_models":
            return { models: [], all_answered: true };
          case "tool_models":
          case "finished_tasks":
            return [];
          case "run_setup_checks_cmd":
            return {
              container_runtime: "Ok",
              hivectl: "Ok",
              github_signin: "Ok",
              claude_signin: "Ok",
            };
          default:
            return null;
        }
      };
      Object.assign(window, {
        saves,
        foragerTest: {
          core: {
            Channel: class {
              close() {}
            },
            invoke: async (command: string, args: Record<string, string> = {}) =>
              structuredClone(run(command, args)),
          },
          event: { listen: async () => () => {} },
        },
      });
    },
    { now, hives },
  );
  await page.goto(url);
};
const saves = (page: Page) =>
  page.evaluate(() => (window as unknown as { saves: unknown[] }).saves);
const box = (page: Page, name: string) => page.getByLabel(name, { exact: true });
const button = (page: Page, name: string) => page.getByRole("button", { name, exact: true });
const contributing = (page: Page) => page.getByRole("region", { name: "Contributing" });

test("each AI tool of a relay has its boxes, which say whose they are", async ({ page }) => {
  await open(page, "/preferences", state);
  const address = box(page, "vLLM address");
  await expect(address).toHaveAccessibleDescription(
    "For the relay docs of the hive bees. Where your server is, without /v1 at the end. It is saved when you press Enter or leave the box.",
  );
  await expect(box(page, "vLLM API key")).toHaveAccessibleDescription(
    "For the relay docs of the hive bees. Kept in this desktop's password store. Leave it empty if your server asks for none.",
  );
  const key = box(page, "OpenRouter API key");
  await expect(key).toHaveAccessibleDescription(
    "For the relay scan of the hive bees. Kept in this desktop's password store.",
  );
  await expect(box(page, "OpenRouter address")).toBeHidden();
  await expect(box(page, "AI tool")).toHaveValue("claude");

  await address.fill("http://gpu.example:8000");
  await address.press("Enter");
  await expect(contributing(page)).toContainText("Saved. The next start uses it.");
  await key.fill(KEY);
  await button(page, "Save the OpenRouter API key").click();
  await expect(button(page, "Remove the OpenRouter API key")).toBeFocused();
  await expect(address).toHaveValue("http://gpu.example:8000");
  expect(await page.content()).not.toContain(KEY);
  expect(await saves(page)).toMatchObject([
    ["set_tool_address", { tool: "vllm", address: "http://gpu.example:8000" }],
    ["set_tool_key", { tool: "openrouter", name: NAMES.openrouter, key: KEY }],
  ]);
});

for (const [tool, first] of TOOLS)
  test(`the link of a relay to add goes to the boxes of ${tool}`, async ({ page }) => {
    await open(page, "/relays", { ...state, relay_tools: {} }, relays({}));
    await box(page, "AI tool").selectOption(tool);
    await page.getByRole("link", { name: "Enter it in Preferences" }).click();
    await expect(page).toHaveURL(new RegExp(`/preferences(\\.html)?#${tool}$`));
    await expect(box(page, first)).toBeFocused();
    await expect(box(page, first)).toBeInViewport();
    await expect(contributing(page)).not.toContainText("No relay uses this now.");
  });

test("a key that no relay uses is listed, and can be removed", async ({ page }) => {
  const now = { ...state, tool_keys: { bob: [NAMES.bob] } };
  await open(page, "/preferences", now);
  const remove = button(page, "Remove the Bob API key");
  await expect(remove).toBeVisible();
  const row = page.locator("#bob-tool-key-row");
  await expect(row).toContainText("No relay uses this now.");
  await remove.click();
  await expect(row).toContainText("Removed. A running relay keeps the key it was started with.");
  await expect(row).toContainText("No relay uses this now.");
  await expect(box(page, "Bob API key")).toBeFocused();
  expect(await saves(page)).toEqual([["remove_tool_key", { tool: "bob", name: NAMES.bob }]]);
});

test("nothing is said about a key while hivectl does not say which relays there are", async ({
  page,
}) => {
  await open(
    page,
    "/preferences#openrouter",
    { ...state, tool_keys: { bob: ["BOB_API_KEY"] } },
    null,
  );
  await expect(box(page, "OpenRouter API key")).toBeFocused();
  await expect(button(page, "Remove the Bob API key")).toBeHidden();
  await expect(contributing(page)).not.toContainText("No relay uses this now.");
});

test("the boxes of a tool that becomes the default are where those of the default are", async ({
  page,
}) => {
  await open(page, "/preferences", state);
  await expect(box(page, "OpenRouter API key")).toBeVisible();
  await box(page, "AI tool").selectOption("openrouter");
  await expect(box(page, "API key")).toBeVisible();
  await expect(box(page, "OpenRouter API key")).toBeHidden();
  await expect(box(page, "vLLM address")).toBeVisible();
});

test("a link goes to the boxes of the hive's own tool", async ({ page }) => {
  const now = { ...state, tool: "litellm", hive_tool: "litellm", hive_tools: { bees: "litellm" } };
  await open(page, "/preferences#litellm", now);
  await expect(box(page, "LiteLLM address")).toBeFocused();
});

test("a link goes to the boxes of the default tool", async ({ page }) => {
  await open(page, "/preferences#bob", { ...state, defaults: { tool: "bob", model: NONE } });
  await expect(box(page, "API key")).toBeFocused();
});

// What the Status page has for a relay with a refused key.
const relay = { status: "held", isolation: "podman", version: "6.0.0" };
const refused = {
  ToolKeyRefused: {
    action: "Enter a working one in Preferences, then stop the relay and start it",
  },
};
const row = { mode: "Idle", relay, task: null, reason: null, quota: null };
for (const [tool, url] of [
  ["bob", "/simple-view"],
  ["vllm", "/simple-view"],
  ["bob", "/simple-view#relay=scan"],
])
  test(`Open Preferences goes to the refused key of ${tool} from ${url}`, async ({ page }) => {
    const now = {
      ...state,
      relay,
      relay_tools: tool === "bob" ? {} : { scan: tool },
      relays: [
        { ...row, name: "bees" },
        { ...row, name: "scan", mode: "NeedsAttention", reason: refused },
      ],
      tool_keys: { [tool]: [NAMES[tool]] },
      tool_addresses: { vllm: "http://gpu.example:8000" },
    };
    await open(page, url, now, relays({ scan: tool === "bob" ? "bob" : "openrouter" }));
    const link = page.getByRole("link", { name: /^Open Preferences/ });
    await expect(link).toHaveAttribute("href", `preferences.html#${tool}`);
    await link.click();
    const label = tool === "bob" ? "Bob" : "vLLM";
    await expect(button(page, `Remove the ${label} API key`)).toBeFocused();
    await expect(contributing(page)).toContainText("For the relay scan of the hive bees.");
  });

for (const colorScheme of ["light", "dark"] as const)
  test(`the boxes of the relays' tools fit and are accessible, ${colorScheme}`, async ({
    page,
  }) => {
    await page.emulateMedia({ colorScheme });
    await page.setViewportSize({ width: 600, height: 500 });
    const tools = Object.fromEntries(TOOLS.map(([tool]) => [`relay-for-${tool}`, tool]));
    await open(page, "/preferences", { ...state, relay_tools: tools }, relays(tools));
    for (const [, first] of TOOLS) await expect(box(page, first)).toBeVisible();
    const over = await page.evaluate(() => {
      const main = document.querySelector(".main") as HTMLElement;
      return main.scrollWidth - main.clientWidth;
    });
    expect(over).toBe(0);
    expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
  });
