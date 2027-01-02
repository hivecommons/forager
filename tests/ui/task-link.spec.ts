import { expect, test } from "./scripted-service.ts";
import type { Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

// The running task in the banner of the Status page: a link to it on GitHub.

const task = {
  repository: "example-org/example-repo",
  issue_or_pr: "#123",
  elapsed_seconds: 480,
  progress: null as string | null,
};
const working = {
  mode: "Working",
  reason: null,
  hive: { hub_url: "https://hub.example", hive_name: "example-hive" },
  relay: { hive_name: "example-hive", status: "working", isolation: "podman", version: "6.0.0" },
  task,
  quota: null,
};
const withTask = (change: object) => ({ ...working, task: { ...task, ...change } });

// The page with a scripted app. `open_on_github` fails when `noBrowser` is set.
// Every call but `get_state` is kept in `window.calls`.
const open = async (page: Page, state: object, noBrowser = false) => {
  await page.addInitScript(
    ([state, noBrowser]) => {
      const calls: [string, unknown][] = [];
      let push = (_: { payload: unknown }) => {};
      Object.assign(window, {
        calls,
        send: (payload: unknown) => push({ payload }),
        foragerTest: {
          core: {
            async invoke(command: string, args?: unknown) {
              if (command === "get_state") return state;
              if (command === "joined_hives") return [];
              if (command !== "finished_tasks") calls.push([command, args]);
              if (command === "open_on_github" && !noBrowser) return null;
              throw "Could not open the browser: no program for it";
            },
          },
          event: {
            async listen(event: string, handler: typeof push) {
              if (event === "forager://state") push = handler;
              return () => {};
            },
          },
        },
      });
    },
    [state, noBrowser] as const,
  );
  await page.setViewportSize({ width: 800, height: 600 });
  await page.goto("/simple-view");
  await expect(page.locator("#state-label")).toHaveText("Working");
};
const send = (page: Page, state: object) =>
  page.evaluate((s) => (window as unknown as { send(s: unknown): void }).send(s), state);
const calls = (page: Page) =>
  page.evaluate(() => (window as unknown as { calls: unknown[] }).calls);

const link = (page: Page) => page.locator("#task").getByRole("link");
const field = (page: Page, key: string) => page.locator(`#task dd[data-field="${key}"]`);

test("the banner says how long the task has run, and nothing about its progress", async ({
  page,
}) => {
  await open(page, working);
  for (const progress of [null, "Running the tests"]) {
    await send(page, withTask({ progress }));
    await expect(field(page, "elapsed")).toHaveText("8 min");
    await expect(page.locator("#task")).not.toContainText(/progress|running the tests/i);
  }
});

test("the task is one link that opens it on GitHub, in the browser", async ({ page }) => {
  await open(page, working);
  await expect(link(page)).toHaveCount(1);
  await expect(link(page)).toHaveAccessibleName(
    "example-org/example-repo #123 on GitHub, opens in your browser",
  );
  await expect(link(page)).toHaveAttribute(
    "href",
    "https://github.com/example-org/example-repo/issues/123",
  );
  await expect(link(page).locator('dd[data-field="repository"]')).toBeVisible();
  await expect(link(page).locator('dd[data-field="task"]')).toBeVisible();

  const here = page.url();
  await link(page).click();
  await link(page).press("Enter");
  const asked = ["open_on_github", { repository: "example-org/example-repo", number: "123" }];
  expect(await calls(page)).toEqual([asked, asked]);
  expect(page.url()).toBe(here);
  await expect(page.locator("#error")).toBeEmpty();
});

test("a task that is not an issue of a GitHub repository is plain text", async ({ page }) => {
  await open(page, working);
  for (const change of [
    { repository: "" },
    { repository: "example-repo" },
    { repository: "example-org/example-repo/extra" },
    { repository: "example-org/.." },
    { repository: "gitlab.com/example-repo" },
    { repository: "https://gitlab.com/example-org/example-repo" },
    { repository: "example-org/example-repo?x" },
    { repository: "<img src=x>/example-repo" },
    { issue_or_pr: "" },
    { issue_or_pr: "#" },
    { issue_or_pr: "#12a" },
    { issue_or_pr: "#123/../4" },
    { issue_or_pr: "<b>123</b>" },
  ]) {
    // From a link to text each time, so that nothing of the link is left.
    await send(page, working);
    await expect(link(page)).toHaveCount(1);
    await send(page, withTask(change));
    const shown = { ...task, ...change };
    await expect(link(page), JSON.stringify(change)).toHaveCount(0);
    await expect(field(page, "repository")).toHaveText(shown.repository);
    await expect(field(page, "task")).toHaveText(shown.issue_or_pr);
    await expect(page.locator("#task [aria-label], #task img, #task b")).toHaveCount(0);
    await page.locator("#task-link").click();
  }
  expect(await calls(page)).toEqual([]);
  expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
});

test("a new state keeps the link and the keyboard focus on it", async ({ page }) => {
  await page.clock.install();
  await open(page, working);
  await expect(link(page)).toHaveCount(1);
  await link(page).focus();
  const before = await link(page).elementHandle();
  const same = () => link(page).evaluate((now, before) => now === before, before);

  await page.clock.runFor(60_000);
  await expect(field(page, "elapsed")).toHaveText("9 min");
  await expect(link(page)).toBeFocused();
  expect(await same()).toBe(true);

  await send(page, withTask({ issue_or_pr: "#124" }));
  await expect(link(page)).toHaveAttribute(
    "href",
    "https://github.com/example-org/example-repo/issues/124",
  );
  await expect(link(page)).toHaveAccessibleName(/ #124 on GitHub/);
  await expect(link(page)).toBeFocused();
  expect(await same()).toBe(true);

  // With the focus elsewhere, a new state does not take it.
  const pause = page.getByRole("button", { name: "Pause" });
  await pause.focus();
  await send(page, working);
  await expect(link(page)).toHaveAccessibleName(/ #123 on GitHub/);
  await expect(pause).toBeFocused();
});

test("a link that cannot be opened says so, with the address", async ({ page }) => {
  await open(page, working, true);
  await expect(link(page)).toHaveCount(1);
  await link(page).click();
  await expect(page.getByRole("alert").filter({ hasText: "browser" })).toHaveText(
    "Forager could not open your browser. The task is at this address: https://github.com/example-org/example-repo/issues/123",
  );
  await expect(link(page)).toBeVisible();
});
