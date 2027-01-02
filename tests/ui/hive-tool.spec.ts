import { expect, test } from "./scripted-service.ts";
import type { Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

// The AI tool of one hive, on the Hives page, and the default one of every
// other hive, on the Preferences and Welcome pages.

const SMALLEST = { width: 600, height: 500 };
const NONE = { model: "", effort: "" };
const opus = { model: "claude-opus-5-5", effort: "high" };
const gpt = { model: "gpt-6.2-sol", effort: "high" };

/// The state with the defaults Claude Code and opus, and `own` as the AI tool
/// of the chosen hive.
const state = (own: string | null, more: object = {}) => ({
  mode: "Idle",
  reason: null,
  relay: null,
  task: null,
  quota: null,
  hive: { hub_url: "https://bees.example", hive_name: "bees" },
  quota_reserve_percent: 20,
  tool: own ?? "claude",
  ...(own === null ? {} : { hive_tool: own }),
  defaults: { tool: "claude", model: opus },
  default_model: own === null || own === "claude" ? opus : NONE,
  hive_model: NONE,
  default_limits: {},
  hive_limits: {},
  relay_role: null,
  setup: { consent: "Ok" },
  ...more,
});
const running = {
  mode: "Working",
  relay: { hive_name: "bees", status: "working", isolation: "podman", version: "6.0.0" },
};

// A page with a scripted service. `answers` has the state each call of
// `set_tool` answers with, in order; a text is why it failed. With `hives`,
// what hivectl has saved, Claude Code is signed out until its button is used.
// Every call is kept in `window.calls`.
const open = async (
  page: Page,
  url: string,
  now: object,
  answers: (object | string)[] = [],
  hives: object[] | null = null,
) => {
  await page.addInitScript(
    ({ now, answers, hives }) => {
      let signedIn = hives === null;
      const calls: [string, unknown][] = [];
      let state = now as Record<string, unknown>;
      const run = (command: string, args: Record<string, string>) => {
        switch (command) {
          case "get_state":
            return state;
          case "set_tool": {
            const next = answers.shift();
            if (typeof next === "string") throw next;
            state = next as typeof state;
            return state;
          }
          case "set_relay_model":
            state = { ...state, hive_model: { model: args.model, effort: args.effort } };
            return state;
          case "tool_models":
            return ["claude-opus-5-5"];
          case "offered_models":
            return { models: ["claude-opus-5-5", "gpt-6.2-sol"], all_answered: true };
          case "check_hive_rules":
            return {
              can_start: args.model !== "",
              why: null,
              accepted_models: [],
              min_effort: null,
            };
          case "run_setup_checks_cmd":
            return {
              container_runtime: "Ok",
              hivectl: "Ok",
              github_signin: "Ok",
              claude_signin: signedIn ? "Ok" : { Missing: { fix: "Sign in in your browser." } },
              claude_browser_signin: true,
            };
          case "sign_in_claude_code":
            signedIn = true;
            return null;
          case "default_hub":
            return "https://hub.example.com";
          case "list_hub_hives":
            return [];
          case "joined_hives":
            return hives ?? [];
          default:
            throw new Error(`The test has no answer for ${command}`);
        }
      };
      const handlers: Record<string, (event: { payload: unknown }) => void> = {};
      Object.assign(window, {
        calls,
        handlers,
        foragerTest: {
          core: {
            Channel: class {
              close() {}
            },
            async invoke(command: string, args: Record<string, string> = {}) {
              calls.push([command, args]);
              return structuredClone(run(command, args));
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
    { now, answers, hives },
  );
  await page.goto(url);
};
const asked = (page: Page, command: string) =>
  page.evaluate(
    (command) =>
      (window as unknown as { calls: [string, unknown][] }).calls
        .filter(([name]) => name === command)
        .map(([, args]) => args),
    command,
  );

// What the page saved, in order.
const saves = (page: Page) =>
  page.evaluate(() =>
    (window as unknown as { calls: [string, unknown][] }).calls.filter(([name]) =>
      name.startsWith("set_"),
    ),
  );
const noModel = ["set_relay_model", { hive: "bees", model: "", effort: "" }];
const noTool = ["set_tool", { hive: "bees", tool: "" }];

const tool = (page: Page) => page.getByLabel(/^AI tool/);
// The Hives page has tiles in place of a list; Preferences has the list.
const tiles = (page: Page) => page.getByRole("radiogroup", { name: /^AI tool/ });
const tile = (page: Page, name: string | RegExp) => tiles(page).getByRole("radio", { name });
const picked = (page: Page) => tiles(page).getByRole("radio", { checked: true });
const picks = (page: Page, name: string | RegExp) => tile(page, name).click();
const useDefaults = (page: Page) => page.getByRole("button", { name: "Use the defaults" });

test("when the default tool changes, each tool has one tile and the default's is first", async ({
  page,
}) => {
  await open(page, "/choose-hive", state(null, { defaults: { tool: "pi", model: NONE } }));
  await expect(tiles(page).getByRole("radio")).toHaveCount(14);
  await tile(page, "Pi").first().focus();

  const next = state(null, { defaults: { tool: "claude", model: opus } });
  await page.evaluate(
    (payload) =>
      (
        window as unknown as { handlers: Record<string, (e: { payload: unknown }) => void> }
      ).handlers["forager://state"]({ payload }),
    next,
  );
  await expect(tiles(page).getByRole("radio")).toHaveCount(14);
  await expect(tiles(page).getByRole("radio").first()).toContainText("Claude Code");
  await expect(tiles(page).getByRole("radio").first()).toContainText("Your default");
  await expect(tile(page, /^Pi\b/)).toHaveCount(1);
  await expect(tile(page, /^Pi\b/)).not.toContainText("Your default");
  await expect(picked(page)).toContainText("Your default");
});

test("a hive follows the default tool until it gets its own, and goes back", async ({ page }) => {
  await open(page, "/choose-hive", state(null), [state("codex"), state(null)]);
  await expect(picked(page)).toContainText("Claude Code");
  await expect(picked(page)).toContainText("Your default");
  await expect(page.getByText("This hive uses your defaults.")).toBeVisible();
  await expect(useDefaults(page)).toBeHidden();

  await picks(page, "Codex");
  expect(await asked(page, "set_tool")).toEqual([{ hive: "bees", tool: "codex" }]);
  await expect(page.locator("#tool-own")).toHaveText(" · own");
  await expect(picked(page)).toContainText("Codex");
  await expect(page.getByText("This hive uses your defaults.")).toBeHidden();
  // Codex has no default model here, so there is one to choose.
  await expect(page.getByLabel(/^Model/).locator("option:checked")).toHaveText("Choose a model");

  await useDefaults(page).click();
  await expect(picked(page)).toContainText("Claude Code");
  await expect(picked(page)).toContainText("Your default");
  await expect(page.locator("#tool-own")).toHaveText("");
  await expect(useDefaults(page)).toBeHidden();
  expect((await asked(page, "set_tool"))[1]).toEqual({ hive: "bees", tool: "" });
  await expect(page.getByText("This hive uses your defaults.")).toBeVisible();
});

test("the default itself can be the hive's own tool", async ({ page }) => {
  await open(page, "/choose-hive", state("claude"));
  await expect(page.locator("#tool-own")).toHaveText(" · own");
  // The default's tile also stands for a hive whose own tool is the default.
  await expect(picked(page)).toContainText("Your default");
});

test("the defaults come back with the model the hive has of its own", async ({ page }) => {
  const own = { hive_model: { model: "gpt-6.2-sol", effort: "" } };
  const left = { hive_model: { model: "claude-opus-5-5", effort: "max" } };
  await open(page, "/choose-hive", state("codex", own), [state(null, left)]);
  await expect(page.getByLabel("Model · own")).toHaveValue("gpt-6.2-sol");
  await useDefaults(page).click();
  // The one for its own tool, and also what it had for the default tool.
  await expect.poll(() => saves(page)).toEqual([noModel, noTool, noModel]);
  await expect(page.getByText("This hive uses your defaults.")).toBeVisible();
});

test("the model of the hive's own tool goes with the tool", async ({ page }) => {
  const own = { hive_model: { model: "gpt-6.2-sol", effort: "" } };
  await open(page, "/choose-hive", state("codex", own), [state(null)]);
  await expect(page.getByLabel("Model · own")).toHaveValue("gpt-6.2-sol");
  await useDefaults(page).click();
  await expect(picked(page)).toContainText("Claude Code");
  await expect(picked(page)).toContainText("Your default");
  await expect(page.getByText("This hive uses your defaults.")).toBeVisible();
  // A model is saved for the tool the hive has, so it goes first.
  expect(await saves(page)).toEqual([noModel, noTool]);
});

test("the Default of the AI tool list keeps the model of the tool it leaves", async ({ page }) => {
  const own = { hive_model: { model: "gpt-6.2-sol", effort: "" } };
  await open(page, "/choose-hive", state("codex", own), [state(null)]);
  await picks(page, /Claude Code/);
  await expect(picked(page)).toContainText("Claude Code");
  await expect(picked(page)).toContainText("Your default");
  expect(await saves(page)).toEqual([noTool]);
});

test("a tool that could not be given up leaves the hive able to start", async ({ page }) => {
  const own = { hive_model: { model: "gpt-6.2-sol", effort: "" }, default_model: gpt };
  await open(page, "/choose-hive", state("codex", own), ["The disk is full"]);
  await expect(page.getByLabel("Model · own")).toHaveValue("gpt-6.2-sol");
  await useDefaults(page).click();
  await expect(page.locator("#tool-note")).toHaveText(
    "Could not change the AI tool: The disk is full",
  );
  expect(await saves(page)).toEqual([noModel, noTool]);
  // The hive is asked about the model that is left, and Start waits for that.
  await expect(page.locator("#btn-start")).toBeEnabled();
});

test("while a relay runs the hive keeps its tool, and the button says so", async ({ page }) => {
  const why = "To change the AI tool, stop contributing first, on the Status page.";
  await open(page, "/choose-hive", state("codex", running));
  await expect(tile(page, "Codex")).toBeDisabled();
  await useDefaults(page).click();
  await expect(page.locator("#tool-note")).toHaveText(why);
  expect(await asked(page, "set_tool")).toEqual([]);
  await expect(page.locator("#tool-own")).toHaveText(" · own");
  await expect(picked(page)).toContainText("Codex");
});

test("a service without a tool for each hive has the plain list", async ({ page }) => {
  const { defaults: _, ...older } = state(null);
  await open(page, "/choose-hive", older, [older]);
  await expect(picked(page)).toContainText("Claude Code");
  await expect(picked(page)).not.toContainText("Your default");
  await picks(page, "Codex");
  expect(await asked(page, "set_tool")).toEqual([{ tool: "codex" }]);
});

test("Preferences has the default tool and its model, not the chosen hive's", async ({ page }) => {
  await open(page, "/preferences", state("codex", running), [
    state("codex", { ...running, defaults: { tool: "pi", model: NONE, task_limit: 3 } }),
  ]);
  await expect(tool(page).locator("option:checked")).toHaveText("Claude Code");
  await expect(page.getByLabel("Model", { exact: true })).toHaveValue("claude-opus-5-5");
  await expect(page.getByLabel("Keep for myself")).toBeVisible();
  await expect(
    page.getByRole("region", { name: "Defaults for every hive" }).getByLabel(/^AI tool/),
  ).toBeVisible();
  // The first row that shows has no line of its own under the card's.
  await expect(
    page.getByRole("region", { name: "Contributing" }).locator(".row:visible").first(),
  ).toHaveCSS("border-block-start-width", "0px");
  // The relay that runs has the hive's own tool, so the default can change.
  await expect(tool(page)).toBeEnabled();
  await tool(page).selectOption("pi");
  expect(await asked(page, "set_tool")).toEqual([{ tool: "pi" }]);
  await expect(page.locator("#tool-status")).toHaveText("Saved.");
  await expect(page.getByLabel("Stop after")).toHaveValue("3");
});

test("Preferences keeps the default tool while a relay runs with it", async ({ page }) => {
  await open(page, "/preferences", state(null, running));
  await expect(tool(page)).toBeDisabled();
});

test("Welcome has the default tool too", async ({ page }) => {
  await open(page, "/first-run", state("codex"));
  await expect(tool(page).locator("option:checked")).toHaveText("Claude Code");
});

const codex = { defaults: { tool: "codex", model: NONE } };
const bees = { name: "bees", hub: "https://bees.example", active: true, disabled: false };
const claudeRow = (page: Page) => page.locator("#check-claude-code");
const onward = (page: Page) => page.getByRole("button", { name: "Continue" });

test("Welcome has the sign-in of a hive with Claude Code, and goes on without it", async ({
  page,
}) => {
  await open(page, "/first-run", state("claude", codex), [], [bees]);
  await expect(claudeRow(page)).toContainText("5. Claude Code sign-in");
  await expect(claudeRow(page)).toContainText("The hive bees uses Claude Code.");
  await expect(claudeRow(page).locator(".check-status")).toHaveText("Not signed in");
  await expect(page.locator("#continue-hint")).toHaveText(
    "One step left for bees: Claude Code sign-in.",
  );
  await expect(onward(page)).toBeEnabled();

  await claudeRow(page).getByRole("button", { name: "Sign in to Claude Code" }).click();
  await expect(claudeRow(page).locator(".check-status")).toHaveText("Signed in");
  await expect(page.locator("#continue-hint")).toContainText("All checks passed.");
});

test("Welcome has it for a relay with Claude Code too", async ({ page }) => {
  const relays = { relays: ["docs"], relay_tools: { docs: "claude" } };
  await open(
    page,
    "/first-run",
    state(null, { ...codex, tool: "codex" }),
    [],
    [{ ...bees, ...relays }],
  );
  await expect(claudeRow(page)).toContainText("The relay docs uses Claude Code.");
  await expect(page.locator("#continue-hint")).toHaveText(
    "One step left for docs: Claude Code sign-in.",
  );
});

test("Welcome goes on without the default's sign-in when the hive has another tool", async ({
  page,
}) => {
  await open(page, "/first-run", state("codex"), [], [bees]);
  await expect(claudeRow(page)).toContainText("4. Claude Code sign-in");
  await expect(claudeRow(page).locator(".check-status")).toHaveText("Not signed in");
  await expect(onward(page)).toBeEnabled();
  await expect(page.locator("#continue-hint")).toHaveText(
    "One step left for other hives: Claude Code sign-in.",
  );

  await claudeRow(page).getByRole("button", { name: "Sign in to Claude Code" }).click();
  await expect(page.locator("#continue-hint")).toContainText("All checks passed.");
});

test("Welcome names the relay that needs that sign-in beside such a hive", async ({ page }) => {
  const relays = { relays: ["docs"], relay_tools: { docs: "claude" } };
  await open(page, "/first-run", state("codex"), [], [{ ...bees, ...relays }]);
  await expect(page.locator("#continue-hint")).toHaveText(
    "One step left for docs: Claude Code sign-in.",
  );
  await expect(onward(page)).toBeEnabled();
});

for (const own of [null, "claude"])
  test(`Welcome waits for the sign-in of a hive with ${own ?? "the default"}`, async ({ page }) => {
    await open(page, "/first-run", state(own), [], [bees]);
    await expect(page.locator("#continue-hint")).toHaveText("Step 4 of 4: Claude Code sign-in.");
    await expect(claudeRow(page).locator(".check-status")).toHaveText("Do this now");
    await expect(onward(page)).toBeDisabled();
  });

for (const [own, step] of [
  ["openrouter", "OpenRouter API key"],
  ["vllm", "vLLM address"],
])
  test(`Welcome names what the hive's own tool still needs: ${step}`, async ({ page }) => {
    await open(page, "/first-run", state(own));
    await expect(page.locator("#continue-hint")).toHaveText(
      `One step left for bees: ${step}. You can enter it in Preferences.`,
    );
    await expect(onward(page)).toBeEnabled();
  });

test("Preferences names the hive whose Claude Code is signed out", async ({ page }) => {
  await open(page, "/preferences", state("claude", codex), [], [bees]);
  await expect(page.locator("#checks-desc")).toHaveText(
    "Not ready: Claude Code sign-in, for bees.",
  );
  await expect(page.getByRole("link", { name: "Open setup checklist" })).toBeVisible();
});

for (const colorScheme of ["light", "dark"] as const)
  test(`the hive's own tool fits the smallest window and is accessible, ${colorScheme}`, async ({
    page,
  }) => {
    await page.emulateMedia({ colorScheme });
    await page.setViewportSize(SMALLEST);
    await open(page, "/choose-hive", state("codex"));
    await expect(page.getByLabel("AI tool · own")).toBeVisible();
    const over = await page.evaluate(() => {
      const main = document.querySelector(".main") as HTMLElement;
      return main.scrollWidth - main.clientWidth;
    });
    expect(over).toBe(0);
    expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
  });
