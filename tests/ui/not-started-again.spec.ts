import AxeBuilder from "@axe-core/playwright";
import { expect, test } from "./scripted-service.ts";
import type { Page } from "@playwright/test";

// After a restart one relay runs, and the Status page offers to start the
// others again.

const relay = { status: "working", isolation: "podman", version: "6.0.0" };
const row = (name: string) => ({
  name,
  mode: "Working",
  relay,
  task: { repository: "example-org/garden-app", issue_or_pr: "#495", elapsed_seconds: 240 },
  reason: null,
  quota: null,
});
const state = {
  ...row("bees"),
  hive: { hub_url: "https://hub.example", hive_name: "bees" },
  tool: "claude",
  setup: { consent: "Ok" },
  after_task: null,
  starting: null as object | null,
  relays: [row("bees")],
  ended: [],
  not_started_again: ["docs", "scan"],
};

type Scripted = { calls: [string, unknown][]; show: (state: object) => void };

// `answers` has the state each command leads to. One that is not there fails.
const open = async (page: Page, first: object, answers: Record<string, object> = {}, at = "") => {
  await page.addInitScript(
    ({ first, answers }) => {
      const calls: [string, unknown][] = [];
      let current = first;
      let hear = (_: { payload: object }) => {};
      Object.assign(window, {
        calls,
        show: (next: object) => hear({ payload: next }),
        foragerTest: {
          core: {
            async invoke(command: string, args?: unknown) {
              if (command === "joined_hives") return [{ name: "bees", active: true }];
              if (command === "finished_tasks") return [];
              if (command === "start_contributing" || command.startsWith("dismiss")) {
                calls.push([command, args ?? null]);
                if (!answers[command]) throw "hivectl did not answer";
                current = answers[command];
              }
              return current;
            },
          },
          event: {
            listen: async (name: string, each: typeof hear) => {
              if (name === "forager://state") hear = each;
              return () => {};
            },
          },
        },
      });
    },
    { first, answers },
  );
  await page.goto(`/simple-view${at}`);
};
const calls = (page: Page) => page.evaluate(() => (window as unknown as Scripted).calls);
const show = (page: Page, next: object) =>
  page.evaluate((next) => (window as unknown as Scripted).show(next), next);
const card = (page: Page) => page.locator("#not-started .card");
const button = (page: Page, name: string) => card(page).getByRole("button", { name });

test("the card says which relays have not started again, and starts them", async ({ page }) => {
  const all = { ...state, relays: ["bees", "docs", "scan"].map(row), not_started_again: undefined };
  await open(page, state, { start_contributing: all });
  await expect(card(page).getByRole("heading")).toHaveText("2 relays have not started again");
  await expect(card(page)).toContainText(
    "docs and scan ran until the restart. bees keeps going either way.",
  );
  await expect(page.locator("#state-label")).toHaveText("Working");
  await button(page, "Start again").press("Enter");
  expect(await calls(page)).toEqual([["start_contributing", { resume: true }]]);
  await expect(card(page)).toHaveCount(0);
  await expect(page.locator("#page-title")).toBeFocused();
  await expect(page.locator("#page-title")).toHaveText("Status");
});

test("Dismiss takes the card away and starts nothing", async ({ page }) => {
  const after = { ...state, not_started_again: undefined };
  await open(page, state, { dismiss_not_started_again: after });
  await button(page, "Dismiss").press("Enter");
  expect((await calls(page)).map(([command]) => command)).toEqual(["dismiss_not_started_again"]);
  await expect(card(page)).toHaveCount(0);
  await expect(page.locator("#page-title")).toBeFocused();
});

test("a start or a Dismiss that fails says so and leaves the card", async ({ page }) => {
  await open(page, state);
  await button(page, "Dismiss").click();
  await expect(page.locator("#error")).toHaveText("Could not dismiss that: hivectl did not answer");
  await button(page, "Start again").click();
  await expect(page.locator("#error")).toHaveText("Could not start: hivectl did not answer");
  await expect(button(page, "Start again")).toHaveAttribute("aria-disabled", "false");
});

test("Start again waits while another relay starts", async ({ page }) => {
  await open(page, { ...state, starting: { relay: "docs", downloading: false, since: 1 } });
  await expect(button(page, "Start again")).toHaveAttribute("aria-disabled", "true");
  await button(page, "Start again").press("Enter");
  expect(await calls(page)).toEqual([]);
});

test("the list of all relays has the card, and the page of one relay does not", async ({
  page,
}) => {
  const two = { ...state, relays: [row("bees"), row("docs")], not_started_again: ["scan"] };
  await open(page, two);
  await expect(page.locator("#page-title")).toHaveText("Status");
  await expect(card(page)).toContainText("scan has not started again");
  await expect(card(page)).toContainText("The other relays keep going either way.");
  await page.evaluate(() => (window.location.hash = "#relay=docs"));
  await expect(page.locator("#page-title")).toHaveText("docs");
  await expect(card(page)).toHaveCount(0);
});

test("the keyboard focus stays when the card changes", async ({ page }) => {
  await open(page, state);
  await button(page, "Dismiss").focus();
  await show(page, { ...state, not_started_again: ["scan"] });
  await expect(card(page).getByRole("heading")).toHaveText("scan has not started again");
  await expect(button(page, "Dismiss")).toBeFocused();
});

for (const scheme of ["light", "dark"] as const)
  test(`${scheme}: the card fits the smallest window and is accessible`, async ({ page }) => {
    await page.emulateMedia({ colorScheme: scheme });
    await page.setViewportSize({ width: 600, height: 500 });
    const names = ["documentation-reviewer", "documentation-reviewer.2", "security-scan"];
    const starting = { relay: "security-scan", downloading: true, since: 1 };
    await open(page, { ...state, not_started_again: names, starting });
    await expect(card(page)).toBeVisible();
    // A start under way counts as a relay of the hive, so the page is the
    // overview of all of them: the banner of the one relay is hidden, its
    // card is in the list below, and the cards here are the slow start and
    // the one about the relays that have not started again.
    await expect(page.locator("#state")).toBeHidden();
    const boxes = await page.locator(".now .card:visible").evaluateAll((cards) =>
      cards.map((each) => {
        const { top, bottom, right } = each.getBoundingClientRect();
        return { top, bottom, right };
      }),
    );
    expect(boxes).toHaveLength(2);
    // The distance the cards of every page have.
    expect(boxes[1]!.top - boxes[0]!.bottom).toBeCloseTo(12, 0);
    for (const { right } of boxes) expect(right).toBeLessThanOrEqual(600);
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(
      600,
    );
    expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
  });
