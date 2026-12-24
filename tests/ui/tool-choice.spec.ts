import { expect, test } from "@playwright/test";
import type { Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

// Choosing agy in place of Claude Code: the AI tool list on the Welcome, Hives
// and Preferences pages, and the note on "Your relays".

const WINDOW = { width: 800, height: 600 };
const SMALLEST = { width: 600, height: 500 };

const opus = { model: "claude-opus-5-5", effort: "high" };
const helium = { model: "gemini-helium-medium", effort: "medium" };
const claude = {
  mode: "Idle",
  reason: null,
  relay: null,
  task: null,
  quota: null,
  hive: { hub_url: "https://bees.example", hive_name: "bees" },
  quota_reserve_percent: 20,
  tool: "claude",
  relay_model: opus,
  relay_role: null,
  setup: { consent: "Ok" },
};
const relay = { hive_name: "bees", status: "draining", isolation: "podman", version: "6.0.0" };
const agy = { ...claude, tool: "agy", relay_model: helium };

// A page with a scripted service that has `state`. Claude Code is not signed
// in. Choosing a tool answers with the model saved for it and, for agy, no
// consent. Every call is kept in `window.calls`.
const open = async (page: Page, url: string, state: object, size = WINDOW) => {
  await page.setViewportSize(size);
  await page.addInitScript(
    ({ state, claude, agy }) => {
      let now: Record<string, unknown> = { ...state };
      const calls: [string, unknown][] = [];
      const handlers: Record<string, (event: { payload: unknown }) => void> = {};
      const accepted = { claude: ["claude-opus-5-5"], agy: ["gemini-helium-high"] };
      const run = (command: string, args: Record<string, string>) => {
        switch (command) {
          case "get_state":
            return now;
          case "set_tool":
            if (args.tool === "agy")
              now = { ...agy, setup: { consent: { Missing: { fix: "Review it" } } } };
            else now = claude;
            return now;
          case "set_relay_model":
            now = { ...now, relay_model: { model: args.model, effort: args.effort } };
            return now;
          case "run_setup_checks_cmd":
            return {
              container_runtime: "Ok",
              hivectl: "Ok",
              github_signin: "Ok",
              claude_signin: { Missing: { fix: "Sign in to Claude Code in your browser." } },
              github_browser_signin: true,
              claude_browser_signin: true,
            };
          case "offered_models":
            return { models: accepted[now.tool as "claude" | "agy"], all_answered: true };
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
            return [{ name: "bees", hub: "https://bees.example", active: true, disabled: false }];
          case "plugin:app|version":
            return "1.2.3";
          default:
            throw new Error(`The test has no answer for ${command}`);
        }
      };
      Object.assign(window, {
        calls,
        __TAURI__: {
          core: {
            Channel: class {},
            async invoke(command: string, args: Record<string, string> = {}) {
              calls.push([command, args]);
              return run(command, args);
            },
          },
          event: {
            async listen(event: string, handler: (event: { payload: unknown }) => void) {
              handlers[event] = handler;
              return () => {};
            },
          },
        },
      });
    },
    { state, claude, agy },
  );
  await page.goto(url);
};

const tool = (page: Page) => page.getByLabel("AI tool", { exact: true });
const model = (page: Page) => page.getByLabel("Model", { exact: true });
const effort = (page: Page) => page.getByLabel("Effort");
const asked = (page: Page, command: string) =>
  page.evaluate(
    (command) =>
      (window as unknown as { calls: [string, unknown][] }).calls
        .filter(([name]) => name === command)
        .map(([, args]) => args),
    command,
  );

test("Welcome does not ask for Claude Code when agy is the tool", async ({ page }) => {
  await open(page, "/first-run", claude);
  const go = page.getByRole("button", { name: "Continue" });
  await expect(tool(page)).toHaveValue("claude");
  await expect(page.locator("#continue-hint")).toContainText("Claude Code Sign-In");
  await expect(go).toBeDisabled();

  await tool(page).selectOption("agy (Google Antigravity)");
  await expect(page.getByRole("heading", { name: "agy Sign-In" })).toBeVisible();
  await expect(page.getByRole("heading", { name: "Claude Code Sign-In" })).toBeHidden();
  await expect(go).toBeEnabled();
  expect(await asked(page, "set_tool")).toEqual([{ tool: "agy" }]);

  await tool(page).selectOption("Claude Code");
  await expect(go).toBeDisabled();
});

test("Hives shows the models, the effort and the consent of the tool", async ({ page }) => {
  await open(page, "/choose-hive", claude);
  await expect(model(page)).toHaveValue("claude-opus-5-5");
  await expect(effort(page)).toBeEnabled();
  const start = page.getByRole("button", { name: "Start", exact: true });
  await expect(start).toBeEnabled();

  await tool(page).selectOption("agy");
  await expect(model(page)).toHaveValue("gemini-helium-medium");
  await expect(model(page).locator("option")).toHaveText([
    "Choose a model",
    "gemini-helium-high",
    "gemini-helium-medium",
    "Another model…",
  ]);
  // The effort is part of an agy model's name.
  await expect(effort(page)).toHaveValue("medium");
  await expect(effort(page)).toBeDisabled();
  await model(page).selectOption("gemini-helium-high");
  await expect(effort(page)).toHaveValue("high");
  await expect(page.locator("#tool-note")).toContainText("agy needs a Google sign-in, once");
  // agy needs its own consent.
  await expect(start).toBeDisabled();
  await expect(page.locator("#start-why")).toContainText("Read and agree");

  await tool(page).selectOption("claude");
  await expect(model(page)).toHaveValue("claude-opus-5-5");
  await expect(effort(page)).toBeEnabled();
  await expect(start).toBeEnabled();
});

test("Preferences saves the tool, and a model with the effort in its name", async ({ page }) => {
  await open(page, "/preferences", claude);
  await expect(tool(page)).toHaveValue("claude");
  await expect(page.locator("#checks-desc")).toHaveText("Not ready: Claude Code Sign-In.");
  await tool(page).selectOption("agy");
  await expect(page.locator("#tool-status")).toContainText("Saved. agy needs a Google sign-in");
  await expect(page.locator("#tool-consent")).toBeVisible();
  await expect(page.locator("#checks-desc")).toHaveText("All three are ready.");
  await model(page).selectOption("gemini-helium-high");
  await expect(page.locator("#model-status")).toContainText("Saved: the next start uses");
  expect(await asked(page, "set_relay_model")).toEqual([
    { hive: "bees", model: "gemini-helium-high", effort: "high" },
  ]);
});

for (const url of ["/first-run", "/choose-hive", "/preferences"])
  test(`the tool cannot be changed on ${url} while a relay runs`, async ({ page }) => {
    await open(page, url, { ...agy, relay: { ...relay, status: "working" } });
    await expect(tool(page)).toHaveValue("agy");
    await expect(tool(page)).toBeDisabled();
  });

test("Your relays says why none can be added for agy", async ({ page }) => {
  await open(page, "/relays", agy);
  await expect(page.locator("#tool-note")).toContainText("other relays can only run Claude Code");
  await expect(page.getByRole("heading", { name: "Add a relay" })).toBeHidden();
});

const views = [
  ["welcome", "/first-run", agy],
  ["hives", "/choose-hive", agy],
  ["preferences", "/preferences", agy],
  ["relays", "/relays", agy],
] as const;

for (const [name, url, state] of views)
  for (const colorScheme of ["light", "dark"] as const)
    test(`${name} with agy fits the window and is accessible, ${colorScheme}`, async ({ page }) => {
      await page.emulateMedia({ colorScheme });
      for (const size of [WINDOW, SMALLEST]) {
        await open(page, url, state, size);
        await expect(page.getByText(/agy/).first()).toBeAttached();
        const sideways = await page.evaluate(() =>
          [document.documentElement, ...document.querySelectorAll("main, .window-body")]
            .filter((el) => el.scrollWidth > el.clientWidth)
            .map((el) => el.className),
        );
        expect(sideways).toEqual([]);
        const { violations } = await new AxeBuilder({ page }).analyze();
        expect(violations.map((violation) => violation.id)).toEqual([]);
      }
    });
