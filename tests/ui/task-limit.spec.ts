import { expect, test } from "./scripted-service.ts";
import type { Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

// An AI tool that does not say how much is left, such as Pi: "Stop after" takes
// the place of "Keep for myself", and the Status page counts tasks.

const WINDOW = { width: 800, height: 600 };
const SMALLEST = { width: 600, height: 500 };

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
const pi = {
  ...claude,
  tool: "pi",
  task_limit: 3,
  relay_model: { model: "openai/gpt-6.2-sol", effort: "high" },
};
const relay = { hive_name: "bees", status: "ready", isolation: "podman", version: "6.0.0" };
const done = { taken: 3, limit: 3, done: true };
const taken = (action: string) => ({ TasksTaken: { tasks: 3, action } });
const waits = {
  ...pi,
  relay: { ...relay, tasks: done },
  reason: taken(
    "It still works on its own pull requests, then ends by itself. For more tasks, stop it and start again",
  ),
};
const ended = {
  ...pi,
  relay: { ...relay, status: "stopped" },
  reason: taken("Choose Start to let a relay take more"),
};

const HINT =
  "Pi does not say how much is left, so Forager counts new tasks, not money. After the last one, the relay still fixes its own pull requests, then stops. One big task can still use much of your plan or cost a lot. If your provider has a spending limit, set one there too.";

// A page with a scripted service that has `state`. The calls that save
// something are kept in `window.saves`.
const open = async (page: Page, url: string, state: object, size = WINDOW, refuse = false) => {
  await page.setViewportSize(size);
  await page.addInitScript(
    ({ state, claude, pi, refuse }) => {
      let now: Record<string, unknown> = { ...state };
      const saves: unknown[] = [];
      const run = (command: string, args: Record<string, unknown>) => {
        switch (command) {
          case "get_state":
            return now;
          case "set_tool":
            return (now = args.tool === "pi" ? pi : claude);
          case "set_task_limit":
          case "update_settings":
            saves.push([command, args]);
            if (refuse) throw "Permission denied (os error 13) (command_failed)";
            return (now = { ...now, task_limit: args.limit });
          case "run_setup_checks_cmd":
            return {
              container_runtime: "Ok",
              hivectl: "Ok",
              github_signin: "Ok",
              claude_signin: "Ok",
            };
          case "offered_models":
            return { models: ["openai/gpt-6.2-sol"], all_answered: true };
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
            invoke: async (command: string, args: Record<string, unknown> = {}) =>
              run(command, args),
          },
          event: { listen: async () => () => {} },
        },
      });
    },
    { state, claude, pi, refuse },
  );
  await page.goto(url);
};

const stopAfter = (page: Page) => page.getByLabel("Stop after", { exact: true });
const share = (page: Page) => page.getByLabel("Keep for myself", { exact: true });
const saves = (page: Page) =>
  page.evaluate(() => (window as unknown as { saves: unknown[] }).saves);
const fits = async (page: Page) =>
  expect(
    await page.evaluate(
      () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
    ),
  ).toBe(0);

test("Preferences counts tasks for a tool without a usage reading", async ({ page }) => {
  await open(page, "/preferences.html", claude);
  await expect(share(page)).toHaveValue("20");
  await page.getByLabel("AI tool", { exact: true }).selectOption("Pi");

  const box = stopAfter(page);
  await expect(box).toHaveValue("3");
  await expect(share(page)).toHaveCount(0);
  await expect(box.locator("option")).toHaveText([
    "1 new task",
    "3 new tasks",
    "5 new tasks",
    "10 new tasks",
    "20 new tasks",
    "No limit",
  ]);
  await expect(box).toHaveAccessibleDescription(HINT);

  await box.selectOption("No limit");
  await expect(page.locator("#reserve-status")).toHaveText("Saved. The next start has no limit.");
  await expect(box).toHaveValue("0");
  expect(await saves(page)).toEqual([["set_task_limit", { tool: "pi", limit: 0 }]]);

  // The other tool has its share back, and nothing is said about the limit.
  await page.getByLabel("AI tool", { exact: true }).selectOption("Claude Code");
  await expect(share(page)).toHaveValue("20");
  await expect(page.locator("#reserve-status")).toHaveText("");
});

test("Preferences shows the saved limit again when a new one cannot be saved", async ({ page }) => {
  await open(page, "/preferences.html", pi, WINDOW, true);
  await stopAfter(page).selectOption("10 new tasks");
  await expect(page.locator("#reserve-status")).toHaveText(
    "Could not save after how many tasks to stop: Permission denied (os error 13)",
  );
  await expect(stopAfter(page)).toHaveValue("3");
});

for (const colorScheme of ["light", "dark"] as const) {
  test(`Preferences with a task limit fits and is accessible, ${colorScheme}`, async ({ page }) => {
    await page.emulateMedia({ colorScheme });
    await open(page, "/preferences.html", pi, SMALLEST);
    await expect(stopAfter(page)).toHaveValue("3");
    await fits(page);
    expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
  });
}

test("the Status page counts the tasks of a running relay and shows no usage", async ({ page }) => {
  const running = { ...relay, tasks: { taken: 1, limit: 5, done: false } };
  await open(page, "/simple-view.html", { ...pi, relay: running });
  await expect(page.locator("#tasks-line")).toHaveText("Took 1 of 5 new tasks");
  await expect(page.locator("#usage")).toBeHidden();
});

test("Your relays says that a relay of such a tool stops after its tasks", async ({ page }) => {
  await open(page, "/relays.html", claude, SMALLEST);
  const hint = page.locator("#tasks-hint");
  await expect(hint).toBeHidden();
  await page.getByLabel("AI tool", { exact: true }).selectOption("Pi");
  await expect(hint).toHaveText(
    "Pi does not say how much is left, so each start of this relay stops after a number of new tasks: 3, unless you saved another one for Pi in Preferences.",
  );
  await fits(page);
  await page.getByLabel("AI tool", { exact: true }).selectOption("Claude Code");
  await expect(hint).toBeHidden();
});

test("a relay that took its tasks is no error, and Start lets it take more", async ({ page }) => {
  await open(page, "/simple-view.html", waits, SMALLEST);
  await expect(page.getByRole("heading", { name: "Idle" })).toBeVisible();
  await expect(page.locator("main")).toContainText(
    "Took its 3 new tasks. It still works on its own pull requests, then ends by itself.",
  );
  await fits(page);

  await open(page, "/simple-view.html", ended, SMALLEST);
  await expect(page.getByRole("heading", { name: "Idle" })).toBeVisible();
  await expect(page.locator("main")).toContainText(
    "Took its 3 new tasks. Choose Start to let a relay take more.",
  );
  await expect(page.locator("#tasks-line")).toHaveText("Stops after 3 new tasks");
  await expect(page.getByRole("button", { name: "Start contributing" })).toBeEnabled();
  await fits(page);
});
