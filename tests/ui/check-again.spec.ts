import { expect, test } from "./scripted-service.ts";
import type { Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

// What the Hives page does when the hive could not be asked about its rules:
// it says why, and "Try again" asks once more.

const PROBLEM =
  "the hive has a problem right now (HTTP 500); try again in a few minutes. (command_failed)";
const SHOWN =
  "Could not check the hive\x27s rules: the hive has a problem right now (HTTP 500); try again in a few minutes.";
const ASKING = "Asking the hive again…";

const ACCEPTED = { can_start: true, why: null, accepted_models: [], min_effort: null };
const REFUSED = { ...ACCEPTED, can_start: false, why: "This hive does not accept this model." };

type Asked = { hive: string; model: string; effort: string };

// The page with the hive Alpha chosen and a model saved for it. A check of the
// rules has no answer until `answer` gives one.
const open = async (page: Page) => {
  await page.addInitScript(() => {
    const hub = "https://hub.example";
    const hives = ["Alpha", "Beta"];
    let state = {
      mode: "Idle",
      reason: null,
      relay: null,
      quota_reserve_percent: 20,
      relay_model: { model: "claude-opus-5-5", effort: "high" },
      setup: { consent: "Ok" },
      hive: { hub_url: hub, hive_name: "Alpha" },
    };
    const calls: string[] = [];
    const asked: object[] = [];
    const waiting: { give: (answer: unknown) => void; fail: (error: string) => void }[] = [];
    Object.assign(window, {
      calls,
      asked,
      waiting,
      foragerTest: {
        core: {
          async invoke(command: string, args: { hive: string }) {
            calls.push(command);
            switch (command) {
              case "get_state":
                return state;
              case "default_hub":
                return hub;
              case "list_hub_hives":
                return hives.map((name) => ({
                  name,
                  description: null,
                  open_work: 3,
                  hub_url: `wss://${name}.example/contribute`,
                  joined: true,
                }));
              case "joined_hives":
                return hives.map((name) => ({ name, hub, active: true, disabled: false }));
              case "join_hive":
                state = { ...state, hive: { hub_url: hub, hive_name: args.hive } };
                return state;
              case "offered_models":
                return { models: ["claude-opus-5-5", "claude-sonnet-5-5"], all_answered: true };
              case "check_hive_rules":
                asked.push(args);
                return new Promise((give, fail) => waiting.push({ give, fail }));
              default:
                throw new Error(`The test has no answer for ${command}`);
            }
          },
        },
        event: { listen: async () => () => {} },
      },
    });
  });
  await page.goto("/choose-hive");
  await expect(page.locator("#hives h3")).toHaveCount(2);
};

const asked = (page: Page) => page.evaluate(() => (window as unknown as { asked: Asked[] }).asked);
const calls = (page: Page) => page.evaluate(() => (window as unknown as { calls: string[] }).calls);

// Answer the check number `n`, counted from 0: an error is a text.
const answer = (page: Page, n: number, what: object | string) =>
  page.evaluate(
    ([n, what]) => {
      type Waiting = { give: (answer: unknown) => void; fail: (error: string) => void };
      const check = (window as unknown as { waiting: Waiting[] }).waiting[n as number];
      if (typeof what === "string") check.fail(what);
      else check.give(what);
    },
    [n, what] as const,
  );

const why = (page: Page) => page.locator("#start-why");
const startButton = (page: Page) => page.getByRole("button", { name: "Start", exact: true });
const again = (page: Page) => page.getByRole("button", { name: "Try again", exact: true });

// The check number `n` gets no answer, which the page says beside "Try again".
const failCheck = async (page: Page, n: number) => {
  await answer(page, n, PROBLEM);
  await expect(why(page)).toHaveText(SHOWN);
  await expect(again(page)).toBeVisible();
};

test("Try again repeats only the failed check, and Start can be used once it succeeds", async ({
  page,
}) => {
  await open(page);
  await expect(again(page)).toHaveCount(0);
  await failCheck(page, 0);
  await expect(why(page)).toHaveAttribute("aria-live", "polite");
  await expect(startButton(page)).toBeDisabled();
  const before = (await calls(page)).length;

  // With the keyboard, and pressed again while the hive is being asked.
  await again(page).focus();
  await page.keyboard.press("Enter");
  await expect(why(page)).toHaveText(ASKING);
  await expect(again(page)).toBeFocused();
  await expect(again(page)).toHaveAttribute("aria-disabled", "true");
  await page.keyboard.press("Enter");
  await page.keyboard.press("Enter");
  expect((await calls(page)).slice(before)).toEqual(["check_hive_rules"]);
  const question = { hive: "Alpha", model: "claude-opus-5-5", effort: "high" };
  expect(await asked(page)).toEqual([question, question]);

  // A second failure is said again, and the button keeps the focus.
  await failCheck(page, 1);
  await expect(again(page)).toBeFocused();
  await expect(again(page)).toHaveAttribute("aria-disabled", "false");

  await page.keyboard.press("Enter");
  await expect(why(page)).toHaveText(ASKING);
  await answer(page, 2, ACCEPTED);
  await expect(startButton(page)).toBeEnabled();
  await expect(startButton(page)).toBeFocused();
  await expect(why(page)).toHaveText("");
  await expect(again(page)).toHaveCount(0);
});

test("there is nothing to try again once the hive has answered with a refusal", async ({
  page,
}) => {
  await open(page);
  await failCheck(page, 0);
  await again(page).focus();
  await page.keyboard.press("Enter");
  await answer(page, 1, REFUSED);
  await expect(why(page)).toHaveText(REFUSED.why);
  await expect(again(page)).toHaveCount(0);
  await expect(page.getByLabel("Model", { exact: true })).toBeFocused();
});

test("an answer to Try again is dropped once another effort or hive is chosen", async ({
  page,
}) => {
  await open(page);
  await failCheck(page, 0);
  await again(page).click();
  await expect(why(page)).toHaveText(ASKING);

  // Another effort asks the hive by itself.
  await page.getByLabel("Effort").selectOption("max");
  await expect.poll(async () => (await asked(page)).length).toBe(3);
  await failCheck(page, 2);
  await answer(page, 1, ACCEPTED);
  await expect(why(page)).toHaveText(SHOWN);
  await expect(startButton(page)).toBeDisabled();

  await again(page).click();
  await page.locator("#hives").getByRole("button", { name: "Work for Beta" }).click();
  await expect.poll(async () => (await asked(page)).length).toBe(5);
  await answer(page, 4, ACCEPTED);
  await expect(startButton(page)).toBeEnabled();
  await answer(page, 3, PROBLEM);
  await expect(why(page)).toHaveText("");
  await expect(startButton(page)).toBeEnabled();
  expect((await asked(page)).map(({ hive, effort }) => [hive, effort])).toEqual([
    ["Alpha", "high"],
    ["Alpha", "high"],
    ["Alpha", "max"],
    ["Alpha", "max"],
    ["Beta", "max"],
  ]);
});

for (const colorScheme of ["light", "dark"] as const) {
  test(`Try again fits the smallest window and is accessible, ${colorScheme}`, async ({ page }) => {
    await page.emulateMedia({ colorScheme });
    await page.setViewportSize({ width: 600, height: 500 });
    await open(page);
    await failCheck(page, 0);
    const wide = await page.evaluate(() => {
      const main = document.querySelector("main") as HTMLElement;
      return main.scrollWidth > main.clientWidth;
    });
    expect(wide).toBe(false);
    const { violations } = await new AxeBuilder({ page }).analyze();
    expect(violations.map((v) => v.id)).toEqual([]);
  });
}
