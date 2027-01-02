import { expect, test } from "./scripted-service.ts";
import type { Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

// The memory and CPU limits of a relay: the defaults on the Preferences page,
// and the chosen hive's own on the choose-hive page.

type Limits = { memory_gb?: number; cpus?: number };
interface Service {
  default_limits: Limits;
  hive_limits: Limits;
  // Every save is refused.
  refuse?: boolean;
  // A save is answered only once `window.answer()` is called.
  slow?: boolean;
  running?: boolean;
}

// Opens `path` on a scripted service with the hive alpha chosen, on a computer
// with 16 GB of memory and 4 processors.
async function open(page: Page, path: string, service: Service): Promise<void> {
  await page.addInitScript((service) => {
    const hub = "https://hub.example";
    const calls: [string, unknown][] = [];
    const opus = { model: "claude-opus-5-5", effort: "high" };
    const { refuse, slow, running, ...limits } = service;
    const state = {
      mode: "Idle",
      reason: null,
      relay: running ? { isolation: "podman", status: "ready", model: opus } : null,
      task: null,
      quota_reserve_percent: 20,
      relay_model: opus,
      setup: { consent: "Ok" },
      hive: { hub_url: hub, hive_name: "alpha" },
      ...limits,
    };
    const answers: Record<string, unknown> = {
      default_hub: hub,
      list_hub_hives: [
        { name: "alpha", description: null, open_work: 3, hub_url: hub, joined: true },
      ],
      joined_hives: [],
      describe_hives: [],
      offered_models: { models: [opus.model], all_answered: true },
      check_hive_rules: { can_start: true, why: null, accepted_models: [], min_effort: null },
      computer: { memory_gb: 16, free_memory_gb: 11, cpus: 4 },
      run_setup_checks_cmd: {
        container_runtime: "Ok",
        hivectl: "Ok",
        github_signin: "Ok",
        claude_signin: "Ok",
      },
      "plugin:app|version": "1.2.3",
    };
    Object.assign(window, {
      calls,
      answer() {},
      foragerTest: {
        core: {
          async invoke(command: string, args: { hive: string | null; limits: object }) {
            calls.push([command, args]);
            if (command === "set_limits") {
              if (slow) await new Promise<void>((done) => Object.assign(window, { answer: done }));
              if (refuse) throw "the disk is full";
              if (args.hive === null) state.default_limits = args.limits;
              else state.hive_limits = args.limits;
            }
            // Nothing after it is looked at.
            if (command === "start_contributing") throw "not in this test";
            return command in answers ? answers[command] : { ...state };
          },
        },
        event: { listen: async () => () => {} },
      },
    });
  }, service);
  await page.goto(path);
  await expect(memory(page)).toBeEnabled();
}

const memory = (page: Page) => page.locator("#memory-limit");
const cpus = (page: Page) => page.locator("#cpu-limit");
const own = (page: Page) => page.getByText("· own");
const reset = (page: Page) => page.getByRole("button", { name: "Use the defaults" });
const status = (page: Page) => page.locator("#limits-status");
const shown = (page: Page) =>
  Promise.all([memory(page), cpus(page)].map((list) => list.locator("option:checked").innerText()));

type Scripted = { calls: [string, unknown][]; answer(): void };
// What the page asked the service to save, and the starts, in order.
const asked = (page: Page) =>
  page.evaluate(() =>
    (window as unknown as Scripted).calls
      .filter(([name]) => name === "set_limits" || name === "start_contributing")
      .map(([name, args]) => (name === "set_limits" ? args : name)),
  );

test("Preferences saves the default limits and offers what this computer can give", async ({
  page,
}) => {
  await open(page, "/preferences", { default_limits: {}, hive_limits: {} });
  await expect.poll(() => memory(page).locator("option").last().innerText()).toBe("16 GB");
  expect(await cpus(page).locator("option").allInnerTexts()).toEqual(["1", "2", "3", "4"]);
  // hivectl's own, while none is chosen.
  expect(await shown(page)).toEqual(["4 GB", "2"]);
  await expect(page.getByText("This computer has room for 11 GB.")).toBeVisible();

  await page.getByLabel("Memory limit").selectOption("6 GB");
  await expect(page.locator("#memory-limit-status")).toHaveText(
    "Saved as the default. Used from the next start.",
  );
  await page.getByLabel("CPU limit").selectOption("3");
  await expect(page.locator("#cpu-limit-status")).toContainText("Saved as the default.");
  expect(await asked(page)).toEqual([
    { hive: null, limits: { memory_gb: 6 } },
    { hive: null, limits: { memory_gb: 6, cpus: 3 } },
  ]);
});

test("a default that cannot be saved goes back and says why", async ({ page }) => {
  await open(page, "/preferences", { default_limits: { cpus: 3 }, hive_limits: {}, refuse: true });
  await cpus(page).selectOption("4");
  await expect(page.locator("#cpu-limit-status")).toHaveText(
    "Could not save the limit: the disk is full",
  );
  await expect(cpus(page)).toHaveValue("3");
});

test("a hive follows the defaults until it has limits of its own", async ({ page }) => {
  await open(page, "/choose-hive", { default_limits: { memory_gb: 6 }, hive_limits: {} });
  expect(await shown(page)).toEqual(["Default (6 GB)", "Default (2)"]);
  await expect(own(page).filter({ visible: true })).toHaveCount(0);
  await expect(reset(page)).toBeHidden();

  await memory(page).selectOption("8 GB");
  await expect(status(page)).toHaveText("Saved for alpha. Used from the next start.");
  expect(await shown(page)).toEqual(["8 GB", "Default (2)"]);
  await expect(own(page).filter({ visible: true })).toHaveCount(1);

  await reset(page).focus();
  await page.keyboard.press("Enter");
  await expect(reset(page)).toBeHidden();
  await expect(memory(page)).toBeFocused();
  expect(await shown(page)).toEqual(["Default (6 GB)", "Default (2)"]);
  expect(await asked(page)).toEqual([
    { hive: "alpha", limits: { memory_gb: 8 } },
    { hive: "alpha", limits: {} },
  ]);
});

test("the page says that a running relay keeps its limits", async ({ page }) => {
  await open(page, "/choose-hive", { default_limits: {}, hive_limits: {}, running: true });
  await cpus(page).selectOption("4");
  await expect(status(page)).toContainText("The relay running now keeps its limits until");
});

test("two limits changed at once are both saved, before Start", async ({ page }) => {
  await open(page, "/choose-hive", { default_limits: {}, hive_limits: {}, slow: true });
  await memory(page).selectOption("8 GB");
  await page.evaluate(() =>
    Object.assign(window, { first: (window as unknown as Scripted).answer }),
  );
  await cpus(page).selectOption("4");
  await page.getByRole("button", { name: "Start", exact: true }).click();
  const both = { hive: "alpha", limits: { memory_gb: 8, cpus: 4 } };
  await expect.poll(() => asked(page)).toEqual([{ hive: "alpha", limits: { memory_gb: 8 } }, both]);
  await page.evaluate(() => (window as unknown as { first(): void }).first());
  await page.evaluate(() => (window as unknown as Scripted).answer());
  await expect.poll(async () => (await asked(page)).at(-1)).toBe("start_contributing");
  expect(await shown(page)).toEqual(["8 GB", "4"]);
});

test("Start waits for a limit that cannot be saved, and does not start", async ({ page }) => {
  await open(page, "/choose-hive", {
    default_limits: {},
    hive_limits: {},
    slow: true,
    refuse: true,
  });
  await memory(page).selectOption("8 GB");
  await page.getByRole("button", { name: "Start", exact: true }).click();
  await page.evaluate(() => (window as unknown as Scripted).answer());
  await expect(status(page)).toHaveText("Could not save the limits: the disk is full");
  await expect(page.getByRole("button", { name: "Start", exact: true })).toBeEnabled();
  expect(await asked(page)).toHaveLength(1);
  expect(await shown(page)).toEqual(["Default (4 GB)", "Default (2)"]);
});

for (const colorScheme of ["light", "dark"] as const)
  for (const path of ["/preferences", "/choose-hive"])
    test(`${path} with limits fits the smallest window and is accessible (${colorScheme})`, async ({
      page,
    }) => {
      await page.emulateMedia({ colorScheme });
      await page.setViewportSize({ width: 600, height: 500 });
      await open(page, path, {
        default_limits: { memory_gb: 6 },
        hive_limits: { memory_gb: 8, cpus: 3 },
      });
      const beyond = () =>
        page.evaluate(() => {
          const { scrollWidth, clientWidth } = document.documentElement;
          return scrollWidth - clientWidth;
        });
      expect(await beyond()).toBeLessThanOrEqual(0);
      expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
    });
