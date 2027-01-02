import { expect, test } from "./scripted-service.ts";
import type { Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";
import {
  CLOCK,
  SILENT,
  SITUATIONS,
  SMALLEST,
  WINDOW,
  answerWith,
  asked,
  hold,
  list,
  open,
  overflow,
  relay,
  rows,
  running,
  send,
  tasks,
  working,
} from "./activity-app.ts";

// "Recent work" on the Status page: the last three finished tasks, what stands
// there when there are none, and when they are asked for.

test.use(CLOCK);

const work = (page: Page) => page.locator("#recent-work");

test("Status has the last day in one line and the last three tasks", async ({ page }) => {
  await open(page, "/simple-view", list(tasks));
  const recent = page.getByRole("region", { name: "Recent work" });
  await expect(recent.locator(".work-summary")).toHaveText(
    "In the last 24 hours: 2 finished, 1 pull request opened, 1 handed back, 0 failed.",
  );
  await expect(recent.getByRole("listitem")).toHaveCount(3);
  await expect(recent.locator("time")).toHaveText(["14:05", "12:31", "Yesterday, 22:10"]);

  // It stands between Stop contributing and Details.
  const top = async (selector: string) => (await page.locator(selector).boundingBox())!.y;
  expect(await top("#recent-work")).toBeGreaterThan(await top("#btn-stop"));
  expect(await top("#details-card")).toBeGreaterThan(await top("#recent-work"));

  await recent.getByRole("link", { name: "See all recent work" }).click();
  await expect(page.getByRole("heading", { name: "Activity", level: 1 })).toBeVisible();
  await expect(page.locator('.sidebar [aria-current="page"]')).toHaveText("Activity");
});

test("Status asks again some seconds after a task ends, and not otherwise", async ({ page }) => {
  await open(page, "/simple-view", list([]));
  await expect(work(page)).toContainText("No finished tasks in the last 7 days.");
  await send(page, "forager://state", { ...working, task: { ...running, elapsed_seconds: 99 } });
  await page.clock.runFor(60_000);
  expect(await asked(page)).toEqual([7]);

  await answerWith(page, list(tasks));
  await send(page, "forager://state", { ...working, mode: "Idle", task: null });
  expect(await asked(page)).toEqual([7]);
  await page.clock.runFor(10_000);
  await expect(rows(page)).toHaveCount(3);
  await page.clock.runFor(60_000);
  expect(await asked(page)).toEqual([7, 7]);

  // The task of a named relay counts too.
  const named = { name: "docs", mode: "Working", relay, reason: null, quota: null };
  await send(page, "forager://state", {
    ...working,
    task: null,
    relays: [{ ...named, task: running }],
  });
  await send(page, "forager://state", {
    ...working,
    task: null,
    relays: [{ ...named, task: null }],
  });
  await page.clock.runFor(10_000);
  expect(await asked(page)).toEqual([7, 7, 7]);
});

test("a hive that does not answer holds up nothing else on Status", async ({ page }) => {
  await open(page, "/simple-view", list(tasks), null);
  await hold(page);
  await send(page, "forager://state", { ...working, hive: null });
  await send(page, "forager://state", working);
  await expect(work(page)).toHaveText("Loading your recent work…");
  await expect(page.locator("#state-label")).toHaveText("Working");
  await expect(page.getByRole("button", { name: "Stop contributing" })).toBeEnabled();
  await expect(page.locator("#details-card")).toBeVisible();
});

test("Try again asks the hive once more", async ({ page }) => {
  await open(page, "/simple-view", SILENT);
  await expect(work(page)).toContainText("The hive did not answer");
  await answerWith(page, list(tasks));
  await page.getByRole("button", { name: "Try again" }).focus();
  await page.keyboard.press("Enter");
  await expect(rows(page).first()).toContainText("#482");
  expect(await asked(page)).toEqual([7, 7]);
  // The keyboard goes on from the heading, not from the top of the page.
  await expect(page.locator("#recent-heading")).toBeFocused();
  await expect(page.locator("#recent-said")).toHaveText(/^In the last 24 hours/);
});

test("a background service that is back is asked again, once", async ({ page }) => {
  await open(page, "/simple-view", null);
  await expect(work(page)).toContainText("background service did not answer");
  // A state comes every few seconds, and does not bring a question each time.
  for (let state = 0; state < 5; state++) await send(page, "forager://state", working);
  await expect(work(page)).toContainText("background service did not answer");
  expect((await asked(page)).length).toBeLessThanOrEqual(2);
  await send(page, "forager://disconnected", null);
  await answerWith(page, list(tasks));
  await send(page, "forager://state", working);
  await expect(rows(page).first()).toContainText("#482");
});

for (const colorScheme of ["light", "dark"] as const) {
  test.describe(`${colorScheme} scheme`, () => {
    test.use({ colorScheme });
    for (const [name, answer, text, controls] of SITUATIONS) {
      test(`${name}: it is said, fits the window and is accessible`, async ({ page }) => {
        await page.setViewportSize(WINDOW);
        await open(page, "/simple-view", answer);
        await expect(work(page)).toContainText(text);
        await expect(work(page).locator(".work-actions > *")).toHaveText(controls);
        expect(await overflow(page)).toEqual({ wide: [], cut: [] });
        expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
        await page.setViewportSize(SMALLEST);
        expect(await overflow(page)).toEqual({ wide: [], cut: [] });
      });
    }
  });
}

test("the window itself never scrolls: only the part beside the sidebar does", async ({ page }) => {
  for (const size of [WINDOW, SMALLEST]) {
    await page.setViewportSize(size);
    await open(page, "/simple-view", list(tasks));
    await expect(rows(page)).toHaveCount(3);
    const shifted = await page.evaluate(() => {
      // What dragging a selection past the end of the window does.
      window.scrollTo(0, 10_000);
      return window.scrollY;
    });
    expect(shifted, `${size.width} x ${size.height}`).toBe(0);
    await expect(page.locator(".sidebar-brand")).toBeInViewport({ ratio: 1 });
  }
});

test("the last day is said again when midnight passes in a tab left open", async ({ page }) => {
  await open(page, "/simple-view", list(tasks));
  const recent = page.getByRole("region", { name: "Recent work" });
  await expect(recent.locator(".work-summary")).toHaveText(
    "In the last 24 hours: 2 finished, 1 pull request opened, 1 handed back, 0 failed.",
  );
  await expect(recent.locator("time")).toHaveText(["14:05", "12:31", "Yesterday, 22:10"]);
  // Midnight passes with the tab open: the words are worked out again,
  // without asking the hive more often than before.
  await page.clock.runFor(10 * 60 * 60 * 1000);
  await expect(recent.locator(".work-summary")).toHaveText(
    "In the last 24 hours: 1 finished, 1 pull request opened, 1 handed back, 0 failed.",
  );
  await expect(recent.locator("time")).toHaveText([
    "Yesterday, 14:05",
    "Yesterday, 12:31",
    "Dec 23, 22:10",
  ]);
  expect(await asked(page)).toEqual([7]);
});
