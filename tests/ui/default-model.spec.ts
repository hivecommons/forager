import { expect, test } from "./scripted-service.ts";
import type { Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

// The model and effort: the defaults on the Preferences page, and the chosen
// hive's own on the choose-hive page.

type Choice = { model: string; effort: string };
const NONE = { model: "", effort: "" };
const OPUS = "claude-opus-5-5";
const SONNET = "claude-sonnet-5-5";

interface Service {
  tool?: string;
  default_model: Choice;
  hive_model?: Choice;
  hive_limits?: { memory_gb?: number; cpus?: number };
  relay?: object | null;
  // The hive refuses these models, and every effort below `min_effort`.
  refuses?: string[];
  min_effort?: string;
  // Every save is refused.
  full?: boolean;
  // A save of the hive's own is answered only once `window.answer()` is called.
  slow?: boolean;
}

// Opens `path` on a scripted service with the hive alpha chosen. As the real
// service does, its state has the values the next start uses in `relay_model`.
async function open(page: Page, path: string, service: Service): Promise<void> {
  await page.addInitScript((service) => {
    const hub = "https://hub.example";
    const { refuses = [], min_effort = null, full, slow, ...given } = service;
    const calls: [string, unknown][] = [];
    const waiting: (() => void)[] = [];
    const handlers: ((event: { payload: unknown }) => void)[] = [];
    const none = { model: "", effort: "" };
    let state = {
      mode: "Idle",
      reason: null,
      relay: null,
      task: null,
      tool: "claude",
      quota_reserve_percent: 20,
      setup: { consent: "Ok" },
      hive: { hub_url: hub, hive_name: "alpha" },
      default_limits: {},
      hive_limits: {},
      hive_model: none,
      ...given,
    };
    const now = () => {
      const model = state.hive_model.model || state.default_model.model;
      const effort = state.hive_model.effort || state.default_model.effort || "high";
      return { ...state, ...(model ? { relay_model: { model, effort } } : {}) };
    };
    const models = {
      claude: ["claude-opus-5-5", "claude-sonnet-5-5", "claude-fable-5-2"],
      agy: ["gemini-helium-high", "gemini-helium-medium"],
    }[state.tool as "claude" | "agy"];
    const levels = ["low", "medium", "high", "xhigh", "max"];
    const answers: Record<string, unknown> = {
      default_hub: hub,
      list_hub_hives: ["alpha", "beta"].map((name) => ({
        name,
        description: null,
        open_work: 3,
        hub_url: `${hub}/${name}`,
        joined: true,
      })),
      joined_hives: [],
      describe_hives: [],
      offered_models: {
        models: models.filter((model) => !refuses.includes(model)),
        all_answered: true,
      },
      tool_models: models,
      computer: { memory_gb: 16, free_memory_gb: 11, cpus: 4 },
      run_setup_checks_cmd: {
        container_runtime: "Ok",
        hivectl: "Ok",
        github_signin: "Ok",
        claude_signin: "Ok",
      },
      "plugin:app|version": "1.2.3",
    };
    const run = async (command: string, args: Record<string, never>) => {
      const { model, effort } = args as Record<string, string>;
      switch (command) {
        case "check_hive_rules": {
          const low = min_effort !== null && levels.indexOf(effort) < levels.indexOf(min_effort);
          const why = low ? "This hive needs more effort." : "This hive says no.";
          const can_start = model !== "" && !low && !refuses.includes(model);
          return { can_start, why: can_start ? null : why, accepted_models: [], min_effort };
        }
        case "set_default_model":
          if (full) throw "the disk is full";
          state = { ...state, default_model: { model, effort } };
          return now();
        case "set_relay_model":
          if (slow) await new Promise<void>((done) => waiting.push(done));
          if (full) throw "the disk is full";
          state = { ...state, hive_model: { model, effort } };
          return now();
        case "set_limits":
          state = { ...state, hive_limits: args.limits };
          return now();
        case "join_hive":
          state = { ...state, hive: { hub_url: args.address, hive_name: args.hive } };
          state.hive_model = none;
          return now();
        // Nothing after it is looked at.
        case "start_contributing":
          throw "not in this test";
        default:
          return command in answers ? answers[command] : now();
      }
    };
    Object.assign(window, {
      calls,
      answer: () => waiting.shift()?.(),
      // Something is changed on another page.
      change(part: object) {
        state = { ...state, ...part };
        for (const handler of handlers) handler({ payload: now() });
      },
      foragerTest: {
        core: {
          invoke(command: string, args: Record<string, never> = {}) {
            calls.push([command, args]);
            return run(command, args);
          },
        },
        event: {
          async listen(event: string, handler: (event: { payload: unknown }) => void) {
            if (event === "forager://state") handlers.push(handler);
            return () => {};
          },
        },
      },
    });
  }, service);
  await page.goto(path);
  await expect(page.locator("#memory-limit")).toBeEnabled();
}

const model = (page: Page) => page.locator("#model");
const effort = (page: Page) => page.locator("#effort");
const own = (page: Page) => page.getByText("· own").filter({ visible: true });
const start = (page: Page) => page.getByRole("button", { name: "Start", exact: true });
const reset = (page: Page) => page.getByRole("button", { name: "Use the defaults" });
const status = (page: Page) => page.locator("#limits-status");
const why = (page: Page) => page.locator("#start-why");
const shown = (page: Page) =>
  Promise.all([model(page), effort(page)].map((l) => l.locator("option:checked").innerText()));

type Scripted = { calls: [string, unknown][]; answer(): void; change(part: object): void };
const change = (page: Page, part: object) =>
  page.evaluate((part) => (window as unknown as Scripted).change(part), part);
const answer = (page: Page) => page.evaluate(() => (window as unknown as Scripted).answer());
// What the page asked the service to save, and the starts, in order.
const asked = (page: Page) =>
  page.evaluate(() =>
    (window as unknown as Scripted).calls
      .filter(([name]) => /^set_|^start_/.test(name))
      .map(([name, args]) => (name === "start_contributing" ? name : args)),
  );
const alpha = (model: string, effort: string) => ({ hive: "alpha", model, effort });

test("Preferences saves the default model and effort", async ({ page }) => {
  await open(page, "/preferences", { default_model: NONE });
  await expect(page.locator(".section-title").nth(2)).toHaveText("For all hives together");
  // hivectl's own effort, while none is chosen.
  await expect.poll(() => shown(page)).toEqual(["Choose a model", "high"]);
  await expect(model(page).locator("option")).toHaveCount(5);
  await page.getByLabel("Effort").selectOption("max");
  const saved = "Saved as the default. Used from the next start.";
  await expect(page.locator("#effort-status")).toHaveText(saved);
  await page.getByLabel("Model", { exact: true }).selectOption(OPUS);
  await expect(page.locator("#model-status")).toHaveText(saved);
  await expect(page.locator("#effort-status")).toHaveText("");

  await model(page).selectOption("Another model…");
  await page.getByLabel("Model name").fill(" claude-opus-7 ");
  await page.keyboard.press("Enter");
  await expect(model(page)).toHaveValue("claude-opus-7");
  await expect(model(page)).toBeFocused();
  expect(await asked(page)).toEqual([
    { model: "", effort: "max" },
    { model: OPUS, effort: "max" },
    { model: "claude-opus-7", effort: "max" },
  ]);
});

test("a default that cannot be saved goes back, and a running relay is named", async ({ page }) => {
  const relay = { isolation: "podman", status: "ready" };
  const default_model = { model: OPUS, effort: "high" };
  await open(page, "/preferences", { default_model, full: true });
  await expect(model(page)).toHaveValue(OPUS);
  await model(page).selectOption(SONNET);
  await expect(page.locator("#model-status")).toHaveText(
    "Could not save the model and effort: the disk is full",
  );
  await expect(model(page)).toHaveValue(OPUS);

  const other = await page.context().newPage();
  await open(other, "/preferences", { default_model, relay });
  await effort(other).selectOption("max");
  await expect(other.locator("#effort-status")).toContainText(
    "The relay running now keeps its model and effort until it is stopped and started again.",
  );
});

test("a hive follows the defaults until it has its own", async ({ page }) => {
  await open(page, "/choose-hive", { default_model: { model: OPUS, effort: "max" } });
  await expect.poll(() => shown(page)).toEqual([`Default (${OPUS})`, "Default (max)"]);
  await expect(start(page)).toBeEnabled();
  await expect(status(page)).toHaveText("This hive uses your defaults.");
  await expect(own(page)).toHaveCount(0);
  await expect(reset(page)).toBeHidden();
  // A default changed on another page is asked about and followed.
  await change(page, { default_model: { model: SONNET, effort: "" } });
  await expect.poll(() => shown(page)).toEqual([`Default (${SONNET})`, "Default (high)"]);
  // Opening the page and following a default save nothing.
  expect(await asked(page)).toEqual([]);

  // Saved once the hive accepts it, before any start.
  await effort(page).selectOption("low");
  await expect(status(page)).toHaveText("Saved for alpha. Used from the next start.");
  await expect(own(page)).toHaveCount(1);
  await model(page).selectOption(OPUS);
  await expect(own(page)).toHaveCount(2);
  await change(page, { default_model: { model: SONNET, effort: "max" } });
  expect(await shown(page)).toEqual([OPUS, "low"]);
  await start(page).click();
  await expect
    .poll(() => asked(page))
    .toEqual([alpha("", "low"), alpha(OPUS, "low"), alpha(OPUS, "low"), "start_contributing"]);
});

test("Use the defaults gives up the model, the effort and the limits together", async ({
  page,
}) => {
  await open(page, "/choose-hive", {
    default_model: { model: OPUS, effort: "max" },
    hive_model: { model: SONNET, effort: "low" },
    hive_limits: { cpus: 3 },
  });
  await expect.poll(() => shown(page)).toEqual([SONNET, "low"]);
  await expect(own(page)).toHaveCount(3);
  await reset(page).press("Enter");
  await expect(reset(page)).toBeHidden();
  await expect(page.locator("#memory-limit")).toBeFocused();
  await expect(status(page)).toHaveText("This hive uses your defaults.");
  expect(await shown(page)).toEqual([`Default (${OPUS})`, "Default (max)"]);
  await expect(own(page)).toHaveCount(0);
  expect(await asked(page)).toEqual([{ hive: "alpha", limits: {} }, alpha("", "")]);
  await expect(start(page)).toBeEnabled();
});

test("a hive that refuses the default model needs one of its own", async ({ page }) => {
  await open(page, "/choose-hive", {
    default_model: { model: OPUS, effort: "high" },
    refuses: [OPUS],
  });
  await expect(why(page)).toHaveText(
    `This hive does not accept your default model, ${OPUS}. Choose one for this hive.`,
  );
  await expect(start(page)).toBeDisabled();
  expect(await shown(page)).toEqual(["Choose a model", "Default (high)"]);
  await expect(model(page).locator("option")).not.toContainText([OPUS]);
  await expect(status(page)).toHaveText("");
  // Nothing is chosen in its place.
  expect(await asked(page)).toEqual([]);

  await model(page).selectOption(SONNET);
  await expect(why(page)).toHaveText("");
  await expect(start(page)).toBeEnabled();
  await expect.poll(() => asked(page)).toEqual([alpha(SONNET, "")]);
});

test("a default effort that is too low is what the hive says it is", async ({ page }) => {
  await open(page, "/choose-hive", {
    default_model: { model: OPUS, effort: "low" },
    min_effort: "medium",
  });
  await expect(why(page)).toHaveText("This hive needs more effort.");
  await expect(start(page)).toBeDisabled();
  expect(await shown(page)).toEqual([`Default (${OPUS})`, "Default (low)"]);
  await effort(page).selectOption("high");
  await expect(start(page)).toBeEnabled();
  await expect.poll(() => asked(page)).toEqual([alpha("", "high")]);
});

test("a choice that the hive refuses or that is not saved is not lost sight of", async ({
  page,
}) => {
  const default_model = { model: OPUS, effort: "high" };
  await open(page, "/choose-hive", { default_model, refuses: [SONNET], full: true });
  await model(page).selectOption("Another model…");
  // With no name typed there is no model, not the default one.
  await expect(start(page)).toBeDisabled();
  await page.getByLabel("Model name").fill(SONNET);
  await page.keyboard.press("Enter");
  await expect(why(page)).toHaveText("This hive says no.");
  expect(await asked(page)).toEqual([]);

  // Another hive is not asked for what was picked for this one.
  await page.getByRole("button", { name: "Work for beta" }).click();
  await expect.poll(() => shown(page)).toEqual([`Default (${OPUS})`, "Default (high)"]);
  await expect(start(page)).toBeEnabled();

  await effort(page).selectOption("max");
  await expect(status(page)).toHaveText("Could not save the model and effort: the disk is full");
  await start(page).click();
  await expect(page.locator("#status")).toHaveText(
    "Could not save the model and effort: the disk is full",
  );
  expect(await asked(page)).not.toContain("start_contributing");
});

test("a change back to the saved choice wins over a save on its way", async ({ page }) => {
  const default_model = { model: OPUS, effort: "high" };
  await open(page, "/choose-hive", { default_model, slow: true });
  await effort(page).selectOption("max");
  await expect.poll(() => asked(page)).toHaveLength(1);
  await effort(page).selectOption("Default (high)");
  await expect(start(page)).toBeEnabled();
  await answer(page);
  await expect.poll(() => asked(page)).toEqual([alpha("", "max"), alpha("", "")]);
  await answer(page);
  await expect(own(page)).toHaveCount(0);
  expect((await shown(page))[1]).toBe("Default (high)");
});

test("the name of an agy model says its effort, also for the default", async ({ page }) => {
  await open(page, "/choose-hive", {
    tool: "agy",
    default_model: { model: "gemini-helium-high", effort: "low" },
  });
  await expect(start(page)).toBeEnabled();
  expect(await shown(page)).toEqual(["Default (gemini-helium-high)", "high"]);
  await expect(effort(page)).toBeDisabled();
  await model(page).selectOption("gemini-helium-medium");
  await expect.poll(() => asked(page)).toEqual([alpha("gemini-helium-medium", "")]);
  expect(await shown(page)).toEqual(["gemini-helium-medium", "medium"]);
  await expect(own(page)).toHaveCount(1);
});

test("a choice saved by an earlier Forager is not saved again", async ({ page }) => {
  const helium = { model: "gemini-helium-high", effort: "high" };
  await open(page, "/choose-hive", { tool: "agy", default_model: NONE, hive_model: helium });
  await expect(start(page)).toBeEnabled();
  expect(await shown(page)).toEqual([helium.model, "high"]);
  expect(await asked(page)).toEqual([]);
  // Without a default there is a model to choose.
  await reset(page).click();
  await expect.poll(() => shown(page)).toEqual(["Choose a model", "Default (high)"]);
  await expect(start(page)).toBeDisabled();
});

const LONG = "claude-model-".repeat(8);
for (const colorScheme of ["light", "dark"] as const)
  for (const path of ["/preferences", "/choose-hive"])
    test(`${path} with defaults fits the smallest window and is accessible (${colorScheme})`, async ({
      page,
    }) => {
      await page.emulateMedia({ colorScheme });
      await page.setViewportSize({ width: 600, height: 500 });
      await open(page, path, {
        default_model: { model: LONG, effort: "max" },
        hive_model: { model: "", effort: "low" },
        hive_limits: { memory_gb: 8 },
        refuses: [LONG],
      });
      if (path === "/choose-hive") await expect(why(page)).toContainText("Choose one for this");
      const beyond = () =>
        page.evaluate(() => {
          const { scrollWidth, clientWidth } = document.documentElement;
          return scrollWidth - clientWidth;
        });
      expect(await beyond()).toBeLessThanOrEqual(0);
      expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
    });
