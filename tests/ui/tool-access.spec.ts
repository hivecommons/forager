import { expect, test } from "./scripted-service.ts";
import type { Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

// AI tools that are given an API key, and the address of a server, in
// Preferences: the boxes there, and what the other pages say until then.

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
const litellm = {
  ...openrouter,
  offered: [],
  tool: "litellm",
  relay_model: { model: "team-model", effort: "high" },
};
const llmd = { ...litellm, tool: "llm-d" };
const vllm = { ...litellm, tool: "vllm" };
const bob = {
  ...openrouter,
  tool: "bob",
  offered: [],
  relay_model: null,
  default_model: { model: "", effort: "" },
  default_limits: {},
  tool_keys: { bob: ["BOB_API_KEY"] },
};
const withKey = { ...openrouter, tool_keys: { openrouter: [NAME] } };

// A page with a scripted service that has `state` and keeps keys and addresses
// the way the real one does. With `refuse` it keeps none. The calls that change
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
            const { tool_keys, tool_addresses } = now;
            return (now = { ...tools[args.tool], tool_keys, tool_addresses });
          }
          case "set_tool_key":
          case "remove_tool_key":
          case "set_tool_address":
            saves.push([command, args]);
            if (refuse) throw refuse;
            if (command === "set_tool_address")
              return (now = { ...now, tool_addresses: { [args.tool]: args.address } });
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
            saves.push([command, args]);
            return {
              can_start: args.model !== "" || (args.tool ?? now.tool) === "bob",
              why: null,
              accepted_models: [],
              min_effort: null,
              ...now.rules,
            };
          case "add_relay":
            saves.push([command, args]);
            return now;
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
                relays: ["Scan", "docs"],
                relay_tools: { Scan: "litellm", docs: "litellm" },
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
        foragerTest: {
          core: {
            Channel: class {
              close() {}
            },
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
      tools: { claude, openrouter, litellm, bob } as Record<string, Record<string, unknown>>,
      refuse,
    },
  );
  await page.goto(url);
};

const tool = (page: Page) => page.getByLabel("AI tool", { exact: true });
const key = (page: Page) => page.getByLabel("API key", { exact: true });
const address = (page: Page) => page.getByLabel("Address", { exact: true });
const save = (page: Page) => page.getByRole("button", { name: "Save the API key" });
const remove = (page: Page) => page.getByRole("button", { name: "Remove the API key" });
const calls = (page: Page) =>
  page.evaluate(() => (window as unknown as { saves: [string, Record<string, unknown>][] }).saves);
const saves = async (page: Page) =>
  (await calls(page)).filter(([command]) => command !== "check_hive_rules");

test("Preferences keeps an API key and never shows it again", async ({ page }) => {
  await open(page, "/preferences", claude);
  await expect(tool(page)).toHaveValue("claude");
  await expect(key(page)).toBeHidden();
  await tool(page).selectOption("OpenRouter");
  await expect(page.locator("#tool-sign-in")).toContainText(
    "OpenRouter charges you for each task.",
  );
  await expect(address(page)).toBeHidden();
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
    ["set_tool_key", { tool: "openrouter", name: NAME, key: KEY, address: "" }],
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
  await tool(page).selectOption("LiteLLM");
  await expect(address(page)).toBeVisible();
  await expect(key(page)).toHaveValue("");
});

test("Preferences keeps the address of the contributor's own server", async ({ page }) => {
  await open(page, "/preferences", litellm);
  await expect(key(page)).toHaveAccessibleDescription(
    "Kept in this desktop's password store. Leave it empty if your server asks for none.",
  );
  await address(page).fill("https://proxy.example ");
  await address(page).press("Enter");
  await expect(page.locator("#tool-address-status")).toHaveText("Saved. The next start uses it.");
  expect(await saves(page)).toEqual([
    ["set_tool_address", { tool: "litellm", address: "https://proxy.example" }],
  ]);
  await expect(page.locator("#model-note")).toHaveText(
    'Choose "Another model…" and type the name your LiteLLM server has for the model.',
  );
});

for (const [state, label] of [
  [llmd, "llm-d"],
  [vllm, "vLLM"],
] as const) {
  test(`${label} is lent with the address of your own server`, async ({ page }) => {
    await open(page, "/preferences", state);
    await expect(tool(page).locator("option:checked")).toHaveText(label);
    await expect(address(page)).toBeVisible();
    await expect(page.locator("#model-note")).toContainText(`the name your ${label} server has`);
    // It takes its key as a bearer token.
    await expect(page.locator("#tool-sign-in")).not.toContainText("does not work with it yet");
    await key(page).fill(KEY);
    await key(page).press("Enter");
    await expect(key(page)).toHaveValue("");
    expect(await saves(page)).toEqual([
      ["set_tool_key", { tool: state.tool, name: "ANTHROPIC_AUTH_TOKEN", key: KEY, address: "" }],
    ]);
  });
}

const model = (page: Page) => page.getByLabel("Model", { exact: true });
const effort = (page: Page) => page.getByLabel("Effort", { exact: true });
const itself = (page: Page) => page.locator("#model-itself");

test("Preferences has no model and effort for Bob, and has them back for others", async ({
  page,
}) => {
  await open(page, "/preferences", bob);
  await expect(tool(page).locator("option:checked")).toHaveText("Bob");
  await expect(page.locator("#tool-sign-in")).toHaveText(
    "It uses your Bob API key. Each task uses Bobcoins of your Bob plan or trial.",
  );
  await expect(itself(page)).toContainText("Model and effort");
  await expect(itself(page)).toContainText("Bob chooses these itself. Forager cannot set them.");
  await expect(model(page)).toBeHidden();
  await expect(effort(page)).toBeHidden();
  await expect(page.getByLabel("Memory limit")).toBeEnabled();
  await expect(page.getByLabel("Stop after")).toBeVisible();

  await tool(page).selectOption("Claude Code");
  await expect(itself(page)).toBeHidden();
  await expect(model(page)).toBeVisible();
  await expect(effort(page)).toBeVisible();
});

test("Hives checks and starts Bob without a model and effort", async ({ page }) => {
  await open(page, "/choose-hive", bob);
  await expect(itself(page)).toHaveText(/Model and effort\s*Bob chooses these itself\./);
  await expect(model(page)).toBeHidden();
  await expect(effort(page)).toBeHidden();
  await expect(page.locator("#rules")).toHaveText("This hive accepts this setup.");
  await expect(page.locator("#model-note")).toBeEmpty();
  await expect(page.locator("#limits-hint")).toHaveText(
    /^The (AI tool and )?limits you choose here/,
    { useInnerText: true },
  );
  await expect(page.getByRole("button", { name: "Start", exact: true })).toBeEnabled();
  expect(await calls(page)).toEqual([
    ["check_hive_rules", { hive: "bees", model: "", effort: "" }],
  ]);
});

test("Hives and Your relays say why a hive gives Bob no work", async ({ page }) => {
  const why = "This hive gives work only to the models it lists.";
  const refused = { ...bob, rules: { can_start: false, why } };
  await open(page, "/choose-hive", refused);
  await expect(page.locator("#start-why")).toHaveText(why);
  await expect(page.getByRole("button", { name: "Start", exact: true })).toBeDisabled();
  await open(page, "/relays", refused);
  await expect(page.locator("#rules")).toHaveText(why);
});

test("Your relays adds Bob without a model and effort", async ({ page }) => {
  await open(page, "/relays", bob);
  await expect(itself(page)).toHaveText(/Model and effort\s*Bob chooses these itself\./);
  await expect(model(page)).toBeHidden();
  await expect(effort(page)).toBeHidden();
  await page.getByLabel("Name", { exact: true }).fill("second");
  await page.getByRole("button", { name: "Add relay" }).click();
  await expect(page.locator("#status")).toHaveText("Added second. Choose Start to run it.");
  expect(await saves(page)).toEqual([
    ["add_relay", { name: "second", role: null, model: "", effort: "", tool: "bob" }],
  ]);
  await tool(page).selectOption("OpenRouter");
  await expect(itself(page)).toBeHidden();
  await expect(model(page)).toHaveAttribute("required");
});

test("Status says that Bob chooses its model and effort", async ({ page }) => {
  await open(page, "/simple-view", bob);
  await expect(page.locator("#model-line")).toHaveText("Bob chooses its model and effort");
});

for (const scheme of ["light", "dark"] as const)
  for (const url of ["/choose-hive", "/relays"])
    test(`${url} with Bob fits a small window and is accessible, ${scheme}`, async ({ page }) => {
      await page.emulateMedia({ colorScheme: scheme });
      await open(page, url, bob);
      await expect(itself(page)).toBeVisible();
      // Its label is beside those of the boxes, and looks like them.
      const top = (selector: string) =>
        page.locator(selector).evaluate((el) => el.getBoundingClientRect().top);
      const style = (selector: string) =>
        page.locator(selector).evaluate((el) => {
          const { color, fontSize, fontWeight } = getComputedStyle(el);
          return [color, fontSize, fontWeight];
        });
      // The tiles of the Hives page are a row of their own above it.
      const label = url === "/choose-hive" ? "#tool-label" : 'label[for="tool"]';
      if (url !== "/choose-hive")
        expect(await top("#model-itself")).toBeCloseTo(
          await top(".labelled:has(> .select #tool)"),
          0,
        );
      expect(await style("#model-itself > :first-child")).toEqual(await style(label));
      await page.setViewportSize(SMALLEST);
      const wide = await page.evaluate(() => {
        const main = document.querySelector("main") as HTMLElement;
        return main.scrollWidth - main.clientWidth;
      });
      expect(wide).toBe(0);
      const { violations } = await new AxeBuilder({ page }).analyze();
      expect(violations.map((v) => v.id)).toEqual([]);
    });

test("an address that is refused is said, and the saved one is back", async ({ page }) => {
  const saved = { ...litellm, tool_addresses: { litellm: "https://old.example" } };
  await open(page, "/preferences", saved, { refuse: "Leave out the password (TOOL_KEY)" });
  await expect(address(page)).toHaveValue("https://old.example");
  await address(page).fill("https://me:made-up@proxy.example");
  await page.getByLabel("Role", { exact: true }).focus();
  await expect(page.locator("#tool-address-status")).toContainText("Could not save the address");
  await expect(address(page)).toHaveValue("https://old.example");
});

for (const url of ["/first-run", "/choose-hive", "/relays"]) {
  test(`${url} says what is missing until it is in Preferences`, async ({ page }) => {
    await open(page, url, openrouter);
    const note = page.locator("#tool-sign-in");
    await expect(note).toContainText("OpenRouter needs an API key before it can start.");
    const link = note.getByRole("link", { name: "Enter it in Preferences" });
    await expect(link).toHaveAttribute("href", "preferences.html#openrouter");

    await open(page, url, litellm);
    await expect(note).toContainText(
      "LiteLLM needs the address of your server before it can start.",
    );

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
  await open(page, "/first-run", litellm);
  await expect(page.locator("#check-tool-title")).toHaveText("4. LiteLLM address and key");
});

test("Your relays tells two tools apart that hivectl has one name for", async ({ page }) => {
  await open(page, "/relays", { ...claude, relay_tools: { scan: "openrouter" } });
  // The card's AI tool line names the tool the relay was added with.
  const tool = (name: string) =>
    page.locator(`#relays li[data-relay="${name}"] .relay-card-facts dd`).first();
  await expect(tool("Scan")).toHaveText("OpenRouter");
  await expect(tool("docs")).toHaveText("LiteLLM");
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

  await open(page, "/first-run", litellm);
  await expect(left).toHaveText("One step left: LiteLLM address. You can enter it in Preferences.");
  await open(page, "/first-run", {
    ...litellm,
    tool_addresses: { litellm: "https://proxy.example" },
  });
  await expect(left).toHaveText(done);

  // A check that fails comes first.
  const checks = { hivectl: { Missing: { fix: "Install hivectl." } } };
  await open(page, "/first-run", { ...openrouter, checks });
  await expect(left).toHaveText("One step left: hivectl.");
  await expect(page.locator("#btn-continue")).toBeDisabled();
});

for (const scheme of ["light", "dark"] as const) {
  test(`the boxes fit a small window and are accessible, ${scheme}`, async ({ page }) => {
    await page.emulateMedia({ colorScheme: scheme });
    for (const state of [openrouter, withKey, litellm, llmd, vllm, bob]) {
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
