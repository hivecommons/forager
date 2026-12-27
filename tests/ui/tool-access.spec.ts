import { expect, test } from "@playwright/test";
import type { Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

// AI tools that are given an API key in Preferences: the box there, and what the other pages say until then.

const WINDOW = { width: 800, height: 600 };
const SMALLEST = { width: 600, height: 500 };
const KEY = "made-up-key-0123456789";
const NAME = "ANTHROPIC_API_KEY";

const claude = {
  mode: "Idle",
  reason: null,
  relay: null,
  task: null,
  quota: null,
  hive: { hub_url: "https://bees.example", hive_name: "bees" },
  quota_reserve_percent: 20,
  tool: "claude",
  relay_model: { model: "claude-opus-5-5", effort: "high" },
  relay_role: null,
  setup: { consent: "Ok" },
};
const openrouter = {
  ...claude,
  tool: "openrouter",
  task_limit: 3,
  relay_model: { model: "anthropic/claude-sonnet-5.6", effort: "high" },
  // What the script answers for the models this hive accepts.
  offered: ["anthropic/claude-opus-5.6", "anthropic/claude-sonnet-5.6"],
};
const withKey = { ...openrouter, tool_keys: { openrouter: [NAME] } };

// A page with a scripted service that has `state` and keeps keys the
// way the real one does. With `refuse` it keeps none. The calls that change
// something are kept in `window.saves`.
const open = async (
  page: Page,
  url: string,
  state: object,
  { size = WINDOW, refuse = "" } = {},
) => {
  await page.setViewportSize(size);
  await page.addInitScript(
    ({ state, tools, refuse }) => {
      let now: Record<string, any> = { ...state };
      const saves: unknown[] = [];
      const heard: ((event: { payload: unknown }) => void)[] = [];
      const run = (command: string, args: Record<string, string>) => {
        switch (command) {
          case "get_state":
            return now;
          case "set_tool": {
            return (now = { ...tools[args.tool], tool_keys: now.tool_keys });
          }
          case "set_tool_key":
          case "remove_tool_key":
            saves.push([command, args]);
            if (refuse) throw refuse;
            return (now = {
              ...now,
              tool_keys: command === "set_tool_key" ? { [args.tool]: [args.name] } : {},
            });
          case "run_setup_checks_cmd":
            return {
              container_runtime: "Ok",
              hivectl: "Ok",
              github_signin: "Ok",
              claude_signin: { Missing: { fix: "Sign in." } },
              ...now.checks,
            };
          case "offered_models":
            return { models: tools[args.tool ?? now.tool].offered ?? [], all_answered: true };
          case "check_hive_rules":
            return {
              can_start: args.model !== "",
              why: null,
              accepted_models: [],
              min_effort: null,
            };
          case "default_hub":
            return "https://hub.example";
          case "list_hub_hives":
            return [];
          case "joined_hives":
            return [
              {
                name: "bees",
                hub: "https://bees.example",
                active: true,
                disabled: false,
                relays: [],
              },
            ];
          case "plugin:app|version":
            return "1.2.3";
          default:
            return null;
        }
      };
      Object.assign(window, {
        saves,
        // The service says something new.
        tell: (more: object) => {
          now = { ...now, ...more };
          for (const handler of heard) handler({ payload: now });
        },
        __TAURI__: {
          core: {
            Channel: class {},
            invoke: async (command: string, args: Record<string, string> = {}) =>
              run(command, args),
          },
          event: {
            listen: async (_: string, handler: (event: { payload: unknown }) => void) => {
              heard.push(handler);
              return () => {};
            },
          },
        },
      });
    },
    {
      state,
      tools: { claude, openrouter } as Record<string, Record<string, unknown>>,
      refuse,
    },
  );
  await page.goto(url);
};

const tool = (page: Page) => page.getByLabel("AI tool", { exact: true });
const key = (page: Page) => page.getByLabel("API key", { exact: true });
const save = (page: Page) => page.getByRole("button", { name: "Save the API key" });
const remove = (page: Page) => page.getByRole("button", { name: "Remove the API key" });
const saves = (page: Page) =>
  page.evaluate(() => (window as unknown as { saves: unknown[] }).saves);

test("Preferences keeps an API key and never shows it again", async ({ page }) => {
  await open(page, "/preferences", claude);
  await expect(tool(page)).toHaveValue("claude");
  await expect(key(page)).toBeHidden();
  await tool(page).selectOption("OpenRouter");
  await expect(page.locator("#tool-sign-in")).toContainText(
    "OpenRouter charges you for each task.",
  );
  await expect(key(page)).toHaveAttribute("type", "password");
  await expect(key(page)).toHaveAccessibleDescription("Kept in this desktop's password store.");

  // Nothing is sent without a key.
  await save(page).click();
  await expect(page.locator("#tool-key-status")).toHaveText("Enter an API key first.");
  expect(await saves(page)).toEqual([]);

  await key(page).fill(KEY);
  await key(page).press("Enter");
  await expect(page.locator("#tool-key-desc")).toHaveText(
    "Saved in this desktop's password store.",
  );
  await expect(page.locator("#tool-key-status")).toHaveText("The next start uses it.");
  await expect(key(page)).toBeHidden();
  await expect(remove(page)).toBeFocused();
  expect(await saves(page)).toEqual([
    ["set_tool_key", { tool: "openrouter", name: NAME, key: KEY }],
  ]);
  expect(await page.locator("#tool-key").inputValue()).toBe("");
  expect(await page.content()).not.toContain(KEY);

  await remove(page).click();
  await expect(key(page)).toBeFocused();
  await expect(key(page)).toHaveValue("");
  await expect(remove(page)).toBeHidden();
  expect((await saves(page))[1]).toEqual(["remove_tool_key", { tool: "openrouter", name: NAME }]);
});

test("a key that cannot be kept is not left in the page", async ({ page }) => {
  const refuse = "Forager could not use this desktop's password store (TOOL_KEY)";
  await open(page, "/preferences", openrouter, { refuse });
  await key(page).fill(KEY);
  await save(page).click();
  await expect(page.locator("#tool-key-status")).toContainText("Could not save the key: Forager");
  await expect(page.locator("#tool-key-status")).toHaveClass(/text-danger/);
  await expect(key(page)).toHaveValue("");
  expect(await page.content()).not.toContain(KEY);
});

test("a key typed for one tool does not go to another", async ({ page }) => {
  await open(page, "/preferences", openrouter);
  await key(page).fill(KEY);
  await tool(page).selectOption("Claude Code");
  await expect(key(page)).toBeHidden();
  await tool(page).selectOption("OpenRouter");
  await expect(key(page)).toHaveValue("");
});

for (const url of ["/first-run", "/choose-hive", "/relays"]) {
  test(`${url} says what is missing until it is in Preferences`, async ({ page }) => {
    await open(page, url, openrouter);
    const note = page.locator("#tool-sign-in");
    await expect(note).toContainText("OpenRouter needs an API key before it can start.");
    const link = note.getByRole("link", { name: "Enter it in Preferences" });
    await expect(link).toHaveAttribute("href", "preferences.html");

    await open(page, url, withKey);
    await expect(note).toContainText("It runs Claude Code through your OpenRouter account");
    await expect(note.getByRole("link")).toHaveCount(0);
  });
}

test("Welcome names what the tool needs in its last step", async ({ page }) => {
  await open(page, "/first-run", openrouter);
  await expect(page.locator("#check-tool-title")).toHaveText("4. OpenRouter API key");
  await expect(page.locator("#check-tool-status")).toHaveText("In Preferences");
  await open(page, "/first-run", withKey);
  await expect(page.locator("#check-tool-status")).toHaveText("Saved");
});

test("the line beside Continue on Welcome names what is missing", async ({ page }) => {
  const left = page.locator("#continue-hint");
  const step = "One step left: OpenRouter API key. You can enter it in Preferences.";
  const done = "All checks passed. Click Continue to proceed.";
  const tell = (more: object) =>
    page.evaluate((more) => (window as unknown as { tell(more: object): void }).tell(more), more);
  await open(page, "/first-run", openrouter);
  await expect(left).toHaveText(step);
  await expect(page.locator("#btn-continue")).toBeEnabled();
  // Without a new check of the setup.
  await tell({ tool_keys: { openrouter: [NAME] } });
  await expect(left).toHaveText(done);
  await tell({ tool_keys: {} });
  await expect(left).toHaveText(step);

  // A check that fails comes first.
  const checks = { hivectl: { Missing: { fix: "Install hivectl." } } };
  await open(page, "/first-run", { ...openrouter, checks });
  await expect(left).toHaveText("One step left: hivectl.");
  await expect(page.locator("#btn-continue")).toBeDisabled();
});

for (const scheme of ["light", "dark"] as const) {
  test(`the boxes fit a small window and are accessible, ${scheme}`, async ({ page }) => {
    await page.emulateMedia({ colorScheme: scheme });
    for (const state of [openrouter, withKey]) {
      await open(page, "/preferences", state, { size: SMALLEST });
      await expect(page.getByText("API key", { exact: true })).toBeVisible();
      const wide = await page.evaluate(() => {
        const main = document.querySelector("main") as HTMLElement;
        return main.scrollWidth - main.clientWidth;
      });
      expect(wide).toBe(0);
      const { violations } = await new AxeBuilder({ page }).analyze();
      expect(violations.map((v) => v.id)).toEqual([]);
    }
  });
}
