import { readFileSync } from "node:fs";
import { expect, test } from "@playwright/test";
import type { Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

// The consent page, ui/consent.html, in ui/app.css: the points of the
// statement in one card, the box to tick under it, and an action bar with
// Not now and Agree, in both colour schemes.

// The main window as src-tauri/tauri.conf.json opens it, and its smallest size.
const WINDOW = { width: 800, height: 600 };
const SMALLEST = { width: 600, height: 500 };

// The colours ui/app.css gives the page, a card, the edge of a control, a
// ticked box and an error in each scheme.
const COLOURS = {
  light: {
    page: "rgb(244, 245, 247)",
    card: "rgb(255, 255, 255)",
    edge: "rgb(115, 123, 137)",
    ticked: "rgb(37, 99, 235)",
    error: "rgb(153, 27, 27)",
  },
  dark: {
    page: "rgb(28, 28, 30)",
    card: "rgb(34, 38, 45)",
    edge: "rgb(125, 134, 150)",
    ticked: "rgb(59, 130, 246)",
    error: "rgb(252, 165, 165)",
  },
};

// The statement in the app's own words: docs/getting-started.md quotes it, and
// a test in crates/forager-core/src/join.rs keeps the two the same.
const [, SECTION] = readFileSync("docs/getting-started.md", "utf8").split(/^## 3\. .+$/m);
const POINTS = [...SECTION.split(/^## /m)[0].matchAll(/^\d\. (.+)$/gm)].map((match) => match[1]);
const CONFIRMATION = SECTION.match(/^\*"(.+)"\*$/m)![1];
const STATEMENT = { points: POINTS, confirmation: CONFIRMATION, tool: "claude" };

const state = (hive: string | null, consent: unknown) => ({
  mode: "Idle",
  reason: null,
  relay: null,
  task: null,
  quota: null,
  hive: hive === null ? null : { hub_url: "https://hub.example", hive_name: hive },
  setup: { consent },
});
const MISSING = { Missing: { fix: "Agree to the statement." } };
const NOT_AGREED = state("Alpha", MISSING);
const AGREED = state("Alpha", "Ok");

test.use({ viewport: WINDOW });

// The page with a scripted app. A command answers with the value given for it
// in `answers`, and fails with the text given for it in `refusals`. Every call
// is kept in `window.calls`.
const open = async (
  page: Page,
  answers: Record<string, unknown> = {},
  refusals: Record<string, string> = {},
) => {
  await page.addInitScript(
    ({ answers, refusals }) => {
      const calls: [string, unknown][] = [];
      Object.assign(window, {
        calls,
        __TAURI__: {
          core: {
            async invoke(command: string, args?: unknown) {
              calls.push([command, args]);
              if (command in refusals) throw refusals[command];
              if (command in answers) return answers[command];
              throw `The test has no answer for ${command}`;
            },
          },
          event: { listen: async () => () => {} },
        },
      });
    },
    { answers: { consent_statement: STATEMENT, get_state: NOT_AGREED, ...answers }, refusals },
  );
  await page.goto("/consent");
};

// What the page asked the service to record.
const recorded = (page: Page) =>
  page.evaluate(() =>
    (window as unknown as { calls: [string, unknown][] }).calls
      .filter(([command]) => command === "give_consent")
      .map(([, args]) => args),
  );

const card = (page: Page) => page.locator(".window-body .card");
const bar = (page: Page) => page.locator(".action-bar");
const agree = (page: Page) => bar(page).getByRole("button", { name: "Agree", exact: true });
const notNow = (page: Page) => bar(page).getByRole("button", { name: "Not now", exact: true });
const box = (page: Page) => page.getByRole("checkbox", { name: CONFIRMATION, exact: true });
const news = (page: Page) => bar(page).getByRole("status");

// The elements whose content is wider than they are, and the controls that are
// not between the window's left and right edges.
const tooWide = (page: Page) =>
  page.evaluate(() =>
    [...document.querySelectorAll("*")]
      .filter((el) => {
        const { left, right } = el.getBoundingClientRect();
        return (
          (el.clientWidth > 1 && el.scrollWidth > el.clientWidth) ||
          (el.matches("button, input, label") && (left < 0 || right > innerWidth))
        );
      })
      .map((el) => `${el.tagName.toLowerCase()}#${el.id}.${el.className}`),
  );

test("the points are a numbered list in one card, and the box to tick is under it", async ({
  page,
}) => {
  await open(page);
  await expect(page).toHaveTitle("Forager — What Forager will do");
  await expect(page.getByText("Read this before any task for Alpha runs.")).toBeVisible();
  await expect(card(page)).toHaveCSS("border-top-left-radius", "10px");
  expect(POINTS.length).toBeGreaterThan(1);
  await expect(card(page).getByRole("listitem")).toHaveText(POINTS);
  await expect(card(page).locator("ol")).toHaveCSS("list-style-type", "decimal");
  await expect(card(page).locator("li").first()).toHaveCSS("border-top-width", "0px");

  await expect(box(page)).not.toBeChecked();
  const [points, tick] = [await card(page).boundingBox(), await box(page).boundingBox()];
  expect(tick!.y).toBeGreaterThan(points!.y + points!.height);
});

test("Agree waits for the tick, records the agreement once and goes to Choose a hive", async ({
  page,
}) => {
  await open(page, { give_consent: AGREED });
  await expect(box(page)).toBeVisible();
  await expect(agree(page)).toBeDisabled();

  // The words are part of the box: pressing them ticks it.
  await page.getByText(CONFIRMATION).click();
  await expect(agree(page)).toBeEnabled();
  await page.getByText(CONFIRMATION).click();
  await expect(agree(page)).toBeDisabled();
  expect(await recorded(page)).toEqual([]);

  // Read the calls before the page that comes next replaces them.
  await box(page).check();
  await page.route("**/choose-hive*", (route) => route.abort());
  await agree(page).click();
  await expect.poll(() => recorded(page)).toEqual([{ hive: "Alpha", tool: "claude" }]);
  await page.unroute("**/choose-hive*");

  await open(page, { give_consent: AGREED });
  await box(page).check();
  await agree(page).click();
  await expect(page).toHaveURL(/\/choose-hive(\.html)?$/);
});

test("Not now goes back to Choose a hive without agreeing", async ({ page }) => {
  await open(page);
  await expect(notNow(page)).toBeVisible();
  await page.route("**/choose-hive*", (route) => route.abort());
  await notNow(page).click();
  expect(await recorded(page)).toEqual([]);
  await page.unroute("**/choose-hive*");

  await notNow(page).click();
  await expect(page).toHaveURL(/\/choose-hive(\.html)?$/);
});

test("the keyboard reaches Help, the box, Not now and Agree, in that order", async ({ page }) => {
  await open(page, {}, { give_consent: "The service did not answer." });
  await expect(notNow(page)).toBeVisible();

  await page.keyboard.press("Tab");
  await expect(page.getByRole("button", { name: "Help with this page" })).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(box(page)).toBeFocused();
  await page.keyboard.press("Space");
  await expect(box(page)).toBeChecked();
  await page.keyboard.press("Tab");
  await expect(notNow(page)).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(agree(page)).toBeFocused();
  await expect(agree(page)).toHaveCSS("outline-width", "2px");
  await page.keyboard.press("Enter");
  await expect(news(page)).toHaveText(
    "Could not record your agreement: The service did not answer.",
  );
});

test("a hive already agreed to is named beside Agree", async ({ page }) => {
  await open(page, { get_state: AGREED });
  await expect(news(page)).toHaveText("You have already agreed for Alpha.");
  await expect(news(page)).toBeInViewport({ ratio: 1 });
  await expect(agree(page)).toBeDisabled();
});

test("without a joined hive the box cannot be ticked", async ({ page }) => {
  await open(page, { get_state: state(null, MISSING) });
  await expect(news(page)).toHaveText("Join a hive first.");
  await expect(card(page).getByRole("listitem")).toHaveText(POINTS);
  await expect(box(page)).toBeDisabled();
  await expect(agree(page)).toBeDisabled();
});

test("a statement that does not load leaves no empty card and no box without words", async ({
  page,
}) => {
  await open(page, {}, { consent_statement: "The service did not answer." });
  await expect(news(page)).toHaveText("Could not load the statement: The service did not answer.");
  await expect(card(page)).toBeHidden();
  await expect(page.locator("#agree")).toBeHidden();
  await expect(agree(page)).toBeDisabled();
  await expect(notNow(page)).toBeEnabled();
  expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
});

// An error as long as the ones hivectl gives, and a hive's name without a space.
const LONG_ERROR =
  "Join Alpha before agreeing to work for it: hivectl hives list --output json ended with exit status 1 and said that the profile in the hive folder could not be read";
const LONG_HIVE = "a-hive-with-a-very-long-name-and-not-one-space-in-it".repeat(3);

for (const colorScheme of ["light", "dark"] as const) {
  for (const size of [WINDOW, SMALLEST]) {
    test(`${colorScheme} scheme, ${size.width} x ${size.height}: the page has the design, fits from side to side and is accessible`, async ({
      page,
    }) => {
      const inOrder = async () => {
        expect(await tooWide(page)).toEqual([]);
        await expect(notNow(page)).toBeInViewport({ ratio: 1 });
        await expect(agree(page)).toBeInViewport({ ratio: 1 });
        // The app's content security policy refuses inline styles.
        await expect(page.locator("style, [style]")).toHaveCount(0);
        expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
      };
      await page.emulateMedia({ colorScheme });
      await page.setViewportSize(size);
      await open(page, {}, { give_consent: LONG_ERROR });
      const colours = COLOURS[colorScheme];
      await expect(page.locator("body")).toHaveCSS("background-color", colours.page);
      await expect(card(page)).toHaveCSS("background-color", colours.card);

      // The whole statement and the box are in view without scrolling.
      await expect(card(page)).toBeInViewport({ ratio: 1 });
      await expect(box(page)).toBeInViewport({ ratio: 1 });
      await expect(box(page)).toHaveCSS("border-top-color", colours.edge);
      await inOrder();

      await box(page).check();
      await expect(box(page)).toHaveCSS("background-color", colours.ticked);
      await inOrder();

      // An error is beside the button that failed.
      await agree(page).click();
      await expect(news(page)).toHaveText(`Could not record your agreement: ${LONG_ERROR}`);
      await expect(news(page)).toHaveCSS("color", colours.error);
      await expect(news(page)).toBeInViewport({ ratio: 1 });
      await inOrder();

      await open(page, { get_state: state(LONG_HIVE, "Ok") });
      await expect(news(page)).toHaveText(`You have already agreed for ${LONG_HIVE}.`);
      await inOrder();
    });
  }
}
