import { expect, test } from "./scripted-service.ts";
import type { Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

// The Status page while a relay repairs a pull request of the contributor, or
// looks at the open ones for comments, beside its task or without one.

const task = (number: string, minutes: number) => ({
  repository: "example-org/garden-app",
  issue_or_pr: number,
  elapsed_seconds: minutes * 60,
});
const fix = { ...task("#488", 6), kind: "Repair" };
const look = { repository: "", issue_or_pr: "", elapsed_seconds: 180, kind: "Review" };
const noWork = { NoWork: { action: "Wait for work to become available" } };
const relay = (beside: object[]) => ({ status: "working", isolation: "podman", beside });
const own = (beside: object[], more: object = {}) => ({
  mode: "Working",
  reason: null,
  hive: { hub_url: "https://hub.example", hive_name: "bees" },
  relay: relay(beside),
  task: null as object | null,
  quota: null,
  tool: "claude",
  setup: { consent: "Ok" },
  after_task: null as string | null,
  relays: [] as object[],
  ...more,
});

type Scripted = { calls: [string, unknown][]; push(state: unknown): void; drop(): void };

const open = async (page: Page, first: object) => {
  await page.addInitScript((first) => {
    let current: unknown = first;
    const calls: [string, unknown][] = [];
    const handlers = new Map<string, (event: { payload: unknown }) => void>();
    Object.assign(window, {
      calls,
      push(next: unknown) {
        current = next;
        handlers.get("forager://state")?.({ payload: next });
      },
      drop: () => handlers.get("forager://disconnected")?.({ payload: null }),
      foragerTest: {
        core: {
          async invoke(command: string, args?: unknown) {
            if (command === "joined_hives") return [{ name: "bees", active: true }];
            if (command === "finished_tasks") return [];
            if (command !== "get_state") calls.push([command, args ?? null]);
            return current;
          },
        },
        event: {
          async listen(event: string, handler: (event: { payload: unknown }) => void) {
            handlers.set(event, handler);
            return () => {};
          },
        },
      },
    });
  }, first);
  await page.goto("/simple-view");
};
const push = (page: Page, next: object) =>
  page.evaluate((next) => (window as unknown as Scripted).push(next), next);
const calls = (page: Page) => page.evaluate(() => (window as unknown as Scripted).calls);
const card = (page: Page) => page.locator("#state");
const link = (page: Page) =>
  page.getByRole("link", {
    name: "example-org/garden-app · #488 on GitHub, opens in your browser",
  });

test("the card says what the relay repairs, and leads to the pull request", async ({ page }) => {
  await open(page, own([fix]));
  await expect(card(page)).toContainText("Working");
  await expect(card(page)).toContainText(
    "Repairing your pull request example-org/garden-app · #488",
  );
  await expect(card(page)).toContainText("Running for 6 min");
  await expect(page.locator("#sidebar-status")).toHaveAttribute("data-kind", "working");

  // The time goes on, and the keyboard stays on the link.
  await link(page).focus();
  await push(page, own([{ ...fix, elapsed_seconds: 540 }]));
  await expect(card(page)).toContainText("Running for 9 min");
  await expect(link(page)).toBeFocused();
  await page.keyboard.press("Enter");
  expect(await calls(page)).toEqual([
    ["open_on_github", { repository: "example-org/garden-app", number: "488" }],
  ]);

  await push(page, own([fix, look], { task: task("#495", 18) }));
  await expect(card(page)).toContainText("Also repairing your pull request");
  await expect(card(page)).toContainText("Also checking your open pull requests for comments");
  await push(page, own([], { task: task("#495", 18) }));
  await expect(card(page)).not.toContainText("pull request");
});

test("a lost connection takes the repair away with the task", async ({ page }) => {
  await open(page, own([fix], { task: task("#495", 18) }));
  await expect(page.locator("#beside")).toContainText("#488");
  await page.evaluate(() => (window as unknown as Scripted).drop());
  await expect(page.locator("#state-label")).toHaveText("Not connected");
  await expect(card(page)).not.toContainText("pull request");
});

test("a repair goes on after No new tasks, and the card does not call it idle", async ({
  page,
}) => {
  await open(page, own([fix], { mode: "Draining", reason: noWork }));
  await expect(card(page)).toHaveAttribute("data-kind", "working");
  await expect(card(page)).toContainText("Taking no new tasks.");
  await expect(card(page)).toContainText("Still repairing your pull request");
  const { violations } = await new AxeBuilder({ page }).include("#state").analyze();
  expect(violations).toEqual([]);
});

test("Stop and Quit ask what becomes of a repair", async ({ page }) => {
  await open(page, own([fix]));
  await page.getByRole("button", { name: "Stop contributing" }).click();
  const stop = page.locator("#stop-dialog");
  await expect(
    stop.getByRole("button", { name: "Finish the current task, then stop" }),
  ).toBeVisible();
  // It ends while the question is open: nothing is left to choose.
  await push(page, own([]));
  await expect(stop.locator("#stop-now")).toBeVisible();
  await expect(stop.locator("#stop-finish")).toBeHidden();
  await page.keyboard.press("Escape");
  await push(page, own([fix]));
  await page.getByRole("link", { name: "Quit Forager" }).click();
  await expect(page.locator("#quit-finish")).toBeVisible();
});

test("the cards have the repairs of each relay", async ({ page }) => {
  const docs = (beside: object[], more: object = {}) => ({
    ...own(beside, more),
    name: "docs",
  });
  const state = (docsRow: object) => own([], { relays: [{ ...own([]), name: "bees" }, docsRow] });
  await open(page, state(docs([fix, look], { task: task("#77", 2) })));
  const row = page.locator('#relay-rows li[data-relay="docs"]');
  await expect(row).toContainText("Also repairing your pull request example-org/garden-app · #488");
  await expect(row).toContainText("Also checking your open pull requests for comments");
  await expect(row).toContainText("Running for 6 min");

  await link(page).focus();
  await push(page, state(docs([{ ...fix, elapsed_seconds: 540 }], { task: task("#77", 5) })));
  await expect(row).toContainText("Running for 9 min");
  await expect(link(page)).toBeFocused();
  await page.keyboard.press("Enter");
  expect(await calls(page)).toEqual([
    ["open_on_github", { repository: "example-org/garden-app", number: "488" }],
  ]);
  await push(page, state(docs([look])));
  await expect(row).toContainText("Checking your open pull requests for comments");
  await expect(row.getByRole("link")).toHaveText(["docs", "Settings"]);
});

test("a row with a repair still says why its relay needs attention", async ({ page }) => {
  const reason = { RelayStopFailed: { action: "Choose Stop to try again" } };
  const why = "The relay could not be stopped; it may still take work. Choose Stop to try again.";
  const state = (more: object) =>
    own([], {
      relays: [
        { ...own([]), name: "bees" },
        { ...own([fix], { mode: "NeedsAttention", reason, ...more }), name: "docs" },
      ],
    });
  await open(page, state({ task: task("#77", 2) }));
  const lines = page.locator(
    '#relay-rows li[data-relay="docs"] .relay-card-task p, #relay-rows li[data-relay="docs"] .relay-card-beside, #relay-rows li[data-relay="docs"] .relay-card-task-time, #relay-rows li[data-relay="docs"] .relay-card-why',
  );
  await expect(lines).toHaveText([
    "example-org/garden-app #77",
    "Running for 2 min",
    "Still repairing your pull request example-org/garden-app · #488",
    "Running for 6 min",
    why,
  ]);
  // Without a task the reason is where the task would be, and only there.
  await push(page, state({}));
  await expect(lines).toHaveText([
    why,
    "Still repairing your pull request example-org/garden-app · #488",
    "Running for 6 min",
  ]);
});
