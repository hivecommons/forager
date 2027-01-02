import { expect, test } from "./scripted-service.ts";
import type { Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

// The Model list of the Hives page after the hive could not be asked which
// models it accepts: "Try again" asks for them too, and fills the list.

type Offer = { models: string[]; all_answered: boolean };
type Question = { command: string; hive: string; tool: string; model: string; effort: string };
type Scripted = {
  asked: Question[];
  answer(n: number, what: unknown): void;
  sendState(change: object): void;
};

const DOWN = "the hive has a problem right now (HTTP 500); try again in a few minutes.";
const REFUSED = { can_start: false, why: "Choose a model.", accepted_models: [], min_effort: null };
const ACCEPTED = { ...REFUSED, can_start: true, why: null };
const CLAUDE: Offer = { models: ["claude-opus-5-5", "claude-sonnet-5-5"], all_answered: true };
// What the app gives a page when the hive answers for no model.
const NONE: Offer = { models: [], all_answered: false };

// The page with the hive Alpha chosen. A question to the hive has no answer
// until `answer` gives it one.
const open = async (page: Page, more: object = {}) => {
  await page.addInitScript((more) => {
    const hub = "https://hub.example";
    let state = {
      mode: "Idle",
      reason: null,
      relay: null,
      quota_reserve_percent: 20,
      relay_model: null,
      setup: { consent: "Ok" },
      hive: { hub_url: hub, hive_name: "Alpha" },
      tool: "claude",
      ...more,
    };
    const asked: object[] = [];
    const waiting: { give(answer: unknown): void; fail(error: string): void }[] = [];
    let handler = (_: { payload: unknown }) => {};
    Object.assign(window, {
      asked,
      answer(n: number, what: unknown) {
        if (typeof what === "string") waiting[n].fail(what);
        else waiting[n].give(what);
      },
      sendState(change: object) {
        state = { ...state, ...change };
        handler({ payload: state });
      },
      foragerTest: {
        core: {
          async invoke(command: string, args: object) {
            switch (command) {
              case "get_state":
                return state;
              case "default_hub":
                return hub;
              case "list_hub_hives":
              case "joined_hives":
                return [];
              case "offered_models":
              case "check_hive_rules":
                asked.push({ command, tool: state.tool, ...args });
                return new Promise((give, fail) => waiting.push({ give, fail }));
              default:
                throw new Error(`The test has no answer for ${command}`);
            }
          },
        },
        event: {
          async listen(event: string, handle: typeof handler) {
            if (event === "forager://state") handler = handle;
            return () => {};
          },
        },
      },
    });
  }, more);
  await page.goto("/choose-hive");
  await expect(page.getByRole("status")).toHaveText("0 hives on this hub.");
};

const asked = (page: Page) => page.evaluate(() => (window as unknown as Scripted).asked);
const sendState = (page: Page, change: object) =>
  page.evaluate((change) => (window as unknown as Scripted).sendState(change), change);

// Answer the newest question of `command`, or the one before it.
const answer = async (page: Page, command: string, what: unknown, before = 0) => {
  const questions = (await asked(page)).map((question) => question.command);
  let n = questions.lastIndexOf(command);
  for (let i = 0; i < before; i++) n = questions.lastIndexOf(command, n - 1);
  await page.evaluate(([n, what]) => (window as unknown as Scripted).answer(n as number, what), [
    n,
    what,
  ] as const);
};
const offer = (page: Page, what: Offer, before = 0) => answer(page, "offered_models", what, before);
const rules = (page: Page, what: object | string) => answer(page, "check_hive_rules", what);
const count = async (page: Page, command: string) =>
  (await asked(page)).filter((question) => question.command === command).length;

const model = (page: Page) => page.getByLabel("Model", { exact: true });
const entries = (page: Page) => model(page).locator("option");
const note = (page: Page) => page.locator("#model-note");
const again = (page: Page) => page.getByRole("button", { name: "Try again", exact: true });
const startButton = (page: Page) => page.getByRole("button", { name: "Start", exact: true });
const listOf = (...models: string[]) => ["Choose a model", ...models, "Another model…"];

for (const [tool, name, models] of [
  ["claude", "Claude", CLAUDE.models],
  ["agy", "agy", ["gemini-3.6-pro-high", "claude-opus-5-5-high"]],
] as const) {
  test(`Try again fills the Model list of a hive that was down, for ${name}`, async ({ page }) => {
    await open(page, { tool });
    await offer(page, NONE);
    await rules(page, DOWN);
    const missing = `The hive did not answer for every ${name} model Forager offers.`;
    await expect(note(page)).toContainText(missing);
    await expect(entries(page)).toHaveText(listOf());

    // One button asks for both, and once, however often it is pressed.
    await expect(again(page)).toHaveCount(1);
    await again(page).focus();
    for (let i = 0; i < 3; i++) await page.keyboard.press("Enter");
    await expect(note(page)).toHaveText(`Asking the hive which ${name} models it accepts…`);
    expect(await count(page, "offered_models")).toBe(2);
    expect(await count(page, "check_hive_rules")).toBe(2);

    // Still down: the note is back.
    await offer(page, NONE);
    await rules(page, DOWN);
    await expect(note(page)).toContainText(missing);
    await expect(again(page)).toHaveCount(1);
    await expect(again(page)).toBeFocused();

    await page.keyboard.press("Enter");
    await rules(page, REFUSED);
    await offer(page, { models: [...models], all_answered: true });
    await expect(entries(page)).toHaveText(listOf(...models));
    await expect(note(page)).toHaveText("");
    await expect(again(page)).toHaveCount(0);
    await expect(model(page)).toBeFocused();
    await expect(model(page)).toHaveValue("");
  });
}

test("the list can be asked for again when only the hive's rules were answered", async ({
  page,
}) => {
  await open(page, { relay_model: { model: "claude-opus-5-5", effort: "low" } });
  await rules(page, ACCEPTED);
  await expect(startButton(page)).toBeEnabled();
  await expect(again(page)).toHaveCount(0);
  await offer(page, { models: ["claude-sonnet-5-5"], all_answered: false });
  await expect(entries(page)).toHaveText(listOf("claude-sonnet-5-5", "claude-opus-5-5"));
  await expect(again(page)).toBeVisible();

  await again(page).focus();
  for (let i = 0; i < 3; i++) await page.keyboard.press("Enter");
  await expect(again(page)).toBeFocused();
  await expect(again(page)).toHaveAttribute("aria-disabled", "true");
  expect(await count(page, "offered_models")).toBe(2);
  // Start needs no new answer, and the list keeps what it has.
  expect(await count(page, "check_hive_rules")).toBe(1);
  await expect(startButton(page)).toBeEnabled();
  await offer(page, NONE);
  await expect(note(page)).toContainText("did not answer");
  await expect(entries(page)).toHaveText(listOf("claude-sonnet-5-5", "claude-opus-5-5"));
  await expect(again(page)).toBeFocused();

  await page.keyboard.press("Enter");
  await offer(page, CLAUDE);
  await expect(entries(page)).toHaveText(listOf(...CLAUDE.models));
  await expect(note(page)).toHaveText("");
  await expect(again(page)).toHaveCount(0);
  await expect(startButton(page)).toBeFocused();
  await expect(model(page)).toHaveValue("claude-opus-5-5");
  await expect(page.getByLabel("Effort")).toHaveValue("low");
});

test("a model typed and an effort picked while the hive is asked again are kept", async ({
  page,
}) => {
  await open(page, { relay_model: { model: "claude-opus-5-5", effort: "low" } });
  await offer(page, NONE);
  await rules(page, DOWN);
  await again(page).click();
  await expect.poll(() => count(page, "offered_models")).toBe(2);

  await model(page).selectOption("Another model…");
  await page.getByLabel("Model name").fill("claude-opus-9");
  await page.getByLabel("Effort").selectOption("max");
  await offer(page, CLAUDE);
  await expect(entries(page)).toHaveText(listOf(...CLAUDE.models));
  await expect(page.getByLabel("Model name")).toHaveValue("claude-opus-9");
  await expect(page.getByLabel("Effort")).toHaveValue("max");
  await rules(page, ACCEPTED);
  await expect(startButton(page)).toBeEnabled();
});

test("models asked for again are dropped once another AI tool or hive is chosen", async ({
  page,
}) => {
  await open(page);
  await offer(page, NONE);
  await rules(page, DOWN);
  await again(page).click();
  await expect.poll(() => count(page, "offered_models")).toBe(2);

  const agy = { models: ["gemini-3.6-pro-high"], all_answered: true };
  await sendState(page, { tool: "agy" });
  await expect.poll(() => count(page, "offered_models")).toBe(3);
  await offer(page, CLAUDE, 1);
  await expect(entries(page)).toHaveText(listOf());
  await offer(page, agy);
  await expect(entries(page)).toHaveText(listOf(...agy.models));

  // Back to Claude Code, then to another hive while Alpha is asked again.
  await sendState(page, { tool: "claude" });
  await expect.poll(() => count(page, "offered_models")).toBe(4);
  await offer(page, NONE);
  await rules(page, DOWN);
  await again(page).click();
  await expect.poll(() => count(page, "offered_models")).toBe(5);
  await sendState(page, { hive: { hub_url: "https://beta.example", hive_name: "Beta" } });
  await expect.poll(() => count(page, "offered_models")).toBe(6);
  await offer(page, { models: ["claude-haiku-5-5"], all_answered: true });
  await expect(entries(page)).toHaveText(listOf("claude-haiku-5-5"));
  await offer(page, CLAUDE, 1);
  await expect(entries(page)).toHaveText(listOf("claude-haiku-5-5"));
});

for (const colorScheme of ["light", "dark"] as const) {
  test(`Try again beside the note on the models fits and is accessible, ${colorScheme}`, async ({
    page,
  }) => {
    await page.emulateMedia({ colorScheme });
    await page.setViewportSize({ width: 600, height: 500 });
    await open(page, { relay_model: { model: "claude-opus-5-5", effort: "low" } });
    await rules(page, ACCEPTED);
    await offer(page, NONE);
    await expect(again(page)).toBeVisible();
    const wide = await page.evaluate(() => {
      const main = document.querySelector("main") as HTMLElement;
      return main.scrollWidth > main.clientWidth;
    });
    expect(wide).toBe(false);
    const { violations } = await new AxeBuilder({ page }).analyze();
    expect(violations.map((v) => v.id)).toEqual([]);
  });
}
