import { expect, test } from "./scripted-service.ts";
import type { Page } from "@playwright/test";

// No page offers an effort for an AI tool that none reaches.

const model = "anthropic/claude-sonnet-5.6";
const state = {
  mode: "Idle",
  reason: null,
  relay: null,
  task: null,
  quota: null,
  hive: { hub_url: "https://bees.example", hive_name: "bees" },
  quota_reserve_percent: 20,
  task_limit: 3,
  tool: "openrouter",
  tool_keys: { openrouter: ["ANTHROPIC_API_KEY"] },
  relay_model: { model, effort: "high" },
  hive_model: { model, effort: "low" },
  default_model: { model, effort: "" },
  relay_role: null,
  setup: { consent: "Ok" },
};
const claude = { ...state, tool: "claude" };

const open = async (page: Page, url: string, state: object) => {
  await page.setViewportSize({ width: 800, height: 600 });
  await page.addInitScript((state) => {
    const answers: Record<string, unknown> = {
      get_state: state,
      default_hub: "https://hub.example",
      list_hub_hives: [],
      joined_hives: [
        { name: "bees", hub: "https://bees.example", active: true, disabled: false, relays: [] },
      ],
      offered_models: { models: [], all_answered: true },
      tool_models: [],
      check_hive_rules: { can_start: true, why: null, accepted_models: [], min_effort: null },
      add_relay: state,
      build_commit: null,
      "plugin:app|version": "1.2.3",
    };
    const calls: [string, unknown][] = [];
    Object.assign(window, {
      calls,
      foragerTest: {
        core: {
          Channel: class {
            close() {}
          },
          async invoke(command: string, args: unknown) {
            calls.push([command, args]);
            if (command in answers) return answers[command];
            throw new Error(`The test has no answer for ${command}`);
          },
        },
        event: { listen: async () => () => {} },
      },
    });
  }, state);
  await page.goto(url);
};

const lists = (page: Page) => ({
  // A hive with a model of its own says so in the label.
  model: page.getByLabel(/^Model( · own)?$/),
  effort: page.locator("#effort"),
});

for (const url of ["/preferences", "/choose-hive", "/relays"])
  test(`${url} has no Effort list for a tool that keeps its own effort`, async ({ page }) => {
    await open(page, url, state);
    await expect(lists(page).model).toBeVisible();
    await expect(lists(page).effort).toBeHidden();
    await expect(page.getByText("Effort", { exact: true })).toBeHidden();
  });

for (const url of ["/preferences", "/choose-hive", "/relays"])
  test(`${url} has an Effort list for Claude Code`, async ({ page }) => {
    await open(page, url, claude);
    await expect(lists(page).model).toBeVisible();
    await expect(lists(page).effort).toBeVisible();
  });

for (const url of ["/preferences", "/choose-hive", "/relays"])
  test(`${url} has an Effort list for Oh My Pi`, async ({ page }) => {
    await open(page, url, { ...state, tool: "omp" });
    await expect(lists(page).model).toBeVisible();
    await expect(lists(page).effort).toBeVisible();
  });

test("the AI tool card names the model and no effort", async ({ page }) => {
  await open(page, "/simple-view", state);
  await expect(page.getByText(`Chosen: ${model}`, { exact: true })).toBeVisible();
  await expect(page.getByText("effort high")).toHaveCount(0);
});

test("a relay is added with high, whatever was picked for another tool", async ({ page }) => {
  await open(page, "/relays", claude);
  await lists(page).effort.selectOption("low");
  await page.getByLabel("AI tool", { exact: true }).selectOption("OpenRouter");
  await expect(lists(page).effort).toBeHidden();
  await page.getByLabel("Name", { exact: true }).fill("docs");
  await lists(page).model.selectOption("Another model…");
  await page.getByLabel("Model name", { exact: true }).fill(model);
  await page.getByRole("button", { name: "Add relay" }).click();
  await expect
    .poll(() =>
      page.evaluate(() =>
        (window as unknown as { calls: [string, { effort?: string }][] }).calls
          .filter(([command]) => command === "add_relay")
          .map(([, args]) => args.effort),
      ),
    )
    .toEqual(["high"]);
});
