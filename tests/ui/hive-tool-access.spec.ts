import { expect, test } from "./scripted-service.ts";
import type { Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

// The API key and the address of the AI tool the chosen hive has of its own, in
// Preferences, while another tool is the default.

const SMALLEST = { width: 600, height: 500 };
const KEY = "made-up-key-0123456789";
const NONE = { model: "", effort: "" };

const state = (own: string | null, standard = "claude") => ({
  mode: "Idle",
  reason: null,
  relay: null,
  task: null,
  quota: null,
  hive: { hub_url: "https://bees.example", hive_name: "bees" },
  tool: own ?? standard,
  ...(own === null ? {} : { hive_tool: own }),
  defaults: { tool: standard, model: NONE },
  default_model: NONE,
  relay_role: null,
  setup: { consent: "Ok" },
});

// Preferences with a scripted service that keeps keys and addresses by tool, as
// the real one does. The calls that change something are in `window.saves`.
const open = async (page: Page, now: object) => {
  await page.addInitScript((now) => {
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
        case "run_setup_checks_cmd":
          return {
            container_runtime: "Ok",
            hivectl: "Ok",
            github_signin: "Ok",
            claude_signin: "Ok",
          };
        case "tool_models":
          return [];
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
  }, now);
  await page.goto("/preferences");
  await expect(page.getByLabel("AI tool", { exact: true })).toBeEnabled();
};
const saves = (page: Page) =>
  page.evaluate(() => (window as unknown as { saves: unknown[] }).saves);
const box = (page: Page, name: string) => page.getByLabel(name, { exact: true });

test("the key of the hive's own tool is entered without changing the default", async ({ page }) => {
  await open(page, state("openrouter"));
  await expect(box(page, "AI tool")).toHaveValue("claude");
  await expect(box(page, "API key")).toBeHidden();
  await expect(page.locator("#hive-tool-address-row")).toBeHidden();
  const key = box(page, "OpenRouter API key");
  await expect(key).toHaveAccessibleDescription(
    "For the AI tool of the hive bees. Kept in this desktop's password store.",
  );
  await key.fill(KEY);
  await page.getByRole("button", { name: "Save the OpenRouter API key" }).click();
  await expect(page.locator("#hive-tool-key-status")).toHaveText("The next start uses it.");
  const remove = page.getByRole("button", { name: "Remove the OpenRouter API key" });
  await expect(remove).toBeFocused();
  expect(await page.content()).not.toContain(KEY);
  await remove.click();
  await expect(key).toBeFocused();
  const name = "ANTHROPIC_API_KEY";
  expect(await saves(page)).toEqual([
    ["set_tool_key", { tool: "openrouter", name, key: KEY, address: "" }],
    ["remove_tool_key", { tool: "openrouter", name }],
  ]);
});

for (const [own, label] of [
  ["vllm", "vLLM"],
  ["llm-d", "llm-d"],
  ["litellm", "LiteLLM"],
])
  test(`the address of the hive's own ${label} server is entered too`, async ({ page }) => {
    await open(page, state(own));
    const address = box(page, `${label} address`);
    await address.fill("https://server.example");
    await address.press("Enter");
    await expect(page.locator("#hive-tool-address-status")).toHaveText(
      "Saved. The next start uses it.",
    );
    await expect(box(page, `${label} API key`)).toBeVisible();
    expect(await saves(page)).toEqual([
      ["set_tool_address", { tool: own, address: "https://server.example" }],
    ]);
  });

test("the default tool and the hive's own each keep what is theirs", async ({ page }) => {
  await open(page, state("vllm", "litellm"));
  await box(page, "API key").fill(KEY);
  await box(page, "vLLM address").fill("https://own.example");
  await box(page, "vLLM address").press("Enter");
  await expect(page.locator("#hive-tool-address-status")).toContainText("Saved.");
  // What is typed for the other tool stays, and nothing is said there.
  await expect(box(page, "API key")).toHaveValue(KEY);
  await expect(box(page, "Address")).toHaveValue("");
  await expect(page.locator("#tool-address-status")).toHaveText("");
  await box(page, "Address").fill("https://default.example");
  await box(page, "Address").press("Enter");
  await expect(page.locator("#tool-address-status")).toContainText("Saved.");
  await expect(box(page, "vLLM address")).toHaveValue("https://own.example");
  expect(await saves(page)).toEqual([
    ["set_tool_address", { tool: "vllm", address: "https://own.example" }],
    ["set_tool_address", { tool: "litellm", address: "https://default.example" }],
  ]);
});

for (const [why, now] of [
  ["it follows the default", state(null, "vllm")],
  ["its own is the default too", state("vllm", "vllm")],
  ["its own needs none", state("codex")],
] as const)
  test(`the hive has no boxes of its own when ${why}`, async ({ page }) => {
    await open(page, now);
    await expect(page.locator("#hive-tool-address-row")).toBeHidden();
    await expect(page.locator("#hive-tool-key-row")).toBeHidden();
  });

for (const colorScheme of ["light", "dark"] as const)
  test(`the boxes of the hive's own tool fit and are accessible, ${colorScheme}`, async ({
    page,
  }) => {
    await page.emulateMedia({ colorScheme });
    await page.setViewportSize(SMALLEST);
    await open(page, state("vllm", "litellm"));
    await expect(box(page, "vLLM address")).toBeVisible();
    const over = await page.evaluate(() => {
      const main = document.querySelector(".main") as HTMLElement;
      return main.scrollWidth - main.clientWidth;
    });
    expect(over).toBe(0);
    expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
  });
