import { contentSecurityPolicy, expect, test } from "./scripted-service.ts";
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
  release,
  relay,
  rows,
  send,
  task,
  tasks,
  working,
} from "./activity-app.ts";

// The Activity page, ui/activity.html: the finished tasks the hive lists, what
// stands there when there are none, and when they are asked for. The words for
// a task are in ui/activity-model.test.ts.

test.use(CLOCK);

const work = (page: Page) => page.locator("#work");
const totals = (page: Page) => page.locator(".totals .stat-value");

test("Activity shows the finished work by day, newest first", async ({ page }) => {
  await open(page, "/activity", list(tasks));
  await expect(page.locator("#subtitle")).toHaveText(
    "Your finished work on example-hive, newest first.",
  );
  await expect(page.locator("#work h2")).toHaveText(["Today", "Yesterday", "Monday, December 21"]);
  const today = page.getByRole("region", { name: "Today" }).getByRole("listitem");
  await expect(today).toHaveCount(2);
  await expect(today.first()).toHaveText(
    /example-org\/garden-app #482\s*Finished, and opened pull request #491\s*23 min · claude-opus-5-5, high\s*14:05/,
  );
  await expect(today.first().getByRole("img", { name: "Finished" })).toBeVisible();
  await expect(today.nth(1).getByRole("img", { name: "Handed back" })).toBeVisible();
  await expect(totals(page)).toHaveText(["2", "1", "1", "1"]);
  await expect(page.locator("#foot")).toContainText("also by relays you run outside Forager");
  await expect(page.locator("#more")).toBeHidden();
  expect(await asked(page)).toEqual([7]);

  // The app opens a link to GitHub in the browser.
  await expect(page.getByRole("link", { name: "pull request #491" })).toHaveAttribute(
    "href",
    "https://github.com/example-org/garden-app/pull/491",
  );
  // What a relay wrote is text.
  await expect(rows(page).last()).toContainText("Failed: <img src=x onerror=alert(1)> www");
  await expect(page.locator("#work img")).toHaveCount(0);
});

test("Show keeps the tasks of one kind, and the totals stay", async ({ page }) => {
  await open(page, "/activity", list(tasks.slice(0, 4)));
  await expect(rows(page)).toHaveCount(4);
  const show = page.getByLabel("Show");
  await show.selectOption("Finished");
  await expect(rows(page)).toHaveCount(2);
  await show.selectOption("Handed back");
  await expect(rows(page)).toContainText(["example-org/docs #118"]);
  await expect(page.getByRole("status").first()).toHaveText("1 task shown.");
  await show.selectOption("Failed");
  await expect(work(page)).toHaveText("No task in this period is of that kind.");
  await expect(totals(page)).toHaveText(["2", "1", "1", "0"]);
  // The hive is not asked for what is here already.
  expect(await asked(page)).toEqual([7]);
});

test("a repair that needed no change says so, with its reason, and counts", async ({ page }) => {
  const repair = task({
    number: 471,
    rework: true,
    pushed: false,
    pull_requests: [{ repository: "example-org/garden-app", number: 471 }],
    why: "the pull request was green and mergeable",
  });
  await open(page, "/activity", list([repair]));
  await expect(rows(page)).toHaveCount(1);
  // What the relay wrote is text, and the pull request is a link.
  await expect(rows(page)).toContainText(
    "No change was needed to pull request #471: the pull request was green and mergeable",
  );
  await expect(rows(page).getByRole("img", { name: "Finished" })).toBeVisible();
  await expect(totals(page)).toHaveText(["1", "0", "0", "0"]);
});

test("Period asks again, and a late answer for the last period is not shown", async ({ page }) => {
  await open(page, "/activity", list(tasks));
  await expect(rows(page)).toHaveCount(5);
  await hold(page);
  await answerWith(page, list(tasks.slice(0, 3)));
  await page.getByLabel("Period").selectOption("Last 30 days");
  await expect(work(page)).toHaveText("Loading your work…");
  await answerWith(page, list(tasks.slice(0, 1), { more: true }));
  await page.getByLabel("Period").selectOption("Last 24 hours");
  expect(await asked(page)).toEqual([7, 30, 1]);

  await release(page, 1);
  await expect(rows(page)).toHaveCount(1);
  await expect(page.locator("#more")).toContainText("newest 500 tasks");
  await release(page, 0);
  await page.clock.runFor(1000);
  await expect(rows(page)).toHaveCount(1);
});

test("Activity follows the hive that is chosen", async ({ page }) => {
  await open(page, "/activity", list(tasks));
  await expect(rows(page)).toHaveCount(5);
  await expect(page.locator("#sidebar-status")).toHaveText(/^\s*Working\s*example-hive\s*$/);
  await send(page, "forager://state", working);
  expect(await asked(page)).toEqual([7]);
  await answerWith(page, list(tasks.slice(0, 1), { hive: "other-hive" }));
  const hive = { hub_url: "https://other.example", hive_name: "other-hive" };
  await send(page, "forager://state", { ...working, hive });
  await expect(rows(page)).toHaveCount(1);
  await expect(page.locator("#subtitle")).toContainText("on other-hive");
  await send(page, "forager://disconnected", null);
  await expect(page.locator("#sidebar-status")).toHaveText(/^\s*Not connected\s*$/);
  await expect(rows(page)).toHaveCount(1);
});

test("Activity works under the app's content security policy", async ({ page }) => {
  // The page's content security policy.
  await page.route("**/activity", async (route) => {
    const response = await route.fetch();
    await route.fulfill({
      response,
      headers: { ...response.headers(), "content-security-policy": contentSecurityPolicy },
    });
  });
  const refused: string[] = [];
  page.on("console", (message) => {
    if (message.type() === "error") refused.push(message.text());
  });
  await open(page, "/activity", list(tasks));
  await expect(rows(page)).toHaveCount(5);
  expect(refused).toEqual([]);
});
test("Try again asks the hive once more", async ({ page }) => {
  await open(page, "/activity", SILENT);
  await expect(work(page)).toContainText("The hive did not answer");
  await answerWith(page, list(tasks));
  await page.getByRole("button", { name: "Try again" }).focus();
  await page.keyboard.press("Enter");
  await expect(rows(page).first()).toContainText("#482");
  expect(await asked(page)).toEqual([7, 7]);
  // The keyboard goes on from the heading, not from the top of the page.
  await expect(page.locator("#title")).toBeFocused();
  await expect(page.locator("#said")).toHaveText("5 tasks shown.");
});

test("a background service that is back is asked again, once", async ({ page }) => {
  await open(page, "/activity", null);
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
        await open(page, "/activity", answer);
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

test("the days stay right in a tab left open over midnight", async ({ page }) => {
  await open(page, "/activity", list(tasks));
  await expect(page.locator("#work h2")).toHaveText(["Today", "Yesterday", "Monday, December 21"]);
  // Midnight passes with the tab open: the words that name a day are worked
  // out again, without asking the hive more often than before.
  await page.clock.runFor(10 * 60 * 60 * 1000);
  await expect(page.locator("#work h2")).toHaveText([
    "Thursday, December 24",
    "Wednesday, December 23",
    "Monday, December 21",
  ]);
  expect(await asked(page)).toEqual([7]);
});
