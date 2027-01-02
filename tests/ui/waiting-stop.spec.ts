import { expect, test } from "./scripted-service.ts";
import type { Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

// "Finish the current task" on the Status page: what the page says and offers
// until the task is done.

const working = {
  mode: "Working",
  reason: null,
  hive: { hub_url: "https://hub.example", hive_name: "example-hive" },
  relay: { hive_name: "example-hive", status: "working", isolation: "podman", version: "6.0.0" },
  task: {
    repository: "example-org/example-repo",
    issue_or_pr: "#123",
    elapsed_seconds: 1080,
    progress: "Running the tests",
  },
  quota: {
    tool: "Claude Code",
    percent_remaining: 62,
    reserve_percent: 20,
    window_reset_seconds: null,
  },
};
const noNewTasks = {
  ...working,
  mode: "Draining",
  reason: { NoWork: { action: "Wait for work to become available" } },
};
const waiting = { ...noNewTasks, after_task: "Stop" };

// The page with a scripted app: `get_state` answers with `state`, and
// `keep_contributing` with a working relay.
const open = async (page: Page, state: object) => {
  await page.addInitScript(
    ([state, working]) => {
      const calls: string[] = [];
      Object.assign(window, {
        calls,
        foragerTest: {
          core: {
            async invoke(command: string) {
              // "Recent work" reads by itself, which is no answer to a press.
              if (command === "finished_tasks") throw new Error("Not running");
              // The page asks once what hivectl has saved for the hive.
              if (command === "joined_hives") return [];
              calls.push(command);
              if (command === "get_state") return state;
              if (command === "keep_contributing") return working;
              throw new Error(`The test has no answer for ${command}`);
            },
          },
          event: { listen: async () => () => {} },
        },
      });
    },
    [state, working],
  );
  await page.setViewportSize({ width: 800, height: 600 });
  await page.goto("/simple-view");
  await expect(page.locator("#state-label")).toHaveText("Finishing the current task");
};

const keep = (page: Page) => page.getByRole("button", { name: "Keep contributing" });
const pause = (page: Page) => page.getByRole("button", { name: "Pause" });
const noNew = (page: Page) => page.getByRole("switch", { name: "No new tasks" });

test("while a stop waits for its task, the page says so and offers only what works", async ({
  page,
}) => {
  await open(page, waiting);
  await expect(page.locator("#why")).toHaveText(
    "Forager stops contributing when the current task is done. To go on instead, choose Keep contributing.",
  );
  await expect(keep(page)).toBeVisible();
  await expect(pause(page)).toBeDisabled();
  await expect(noNew(page)).toBeChecked();
  await expect(noNew(page)).toBeDisabled();
  // The controls for the relay still fit the window, with "Recent work" below
  // them, and the page is accessible.
  await expect(page.locator("#btn-stop")).toBeInViewport({ ratio: 1 });
  expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
});

test("Keep contributing takes the stop back and moves the focus to Pause", async ({ page }) => {
  await open(page, waiting);
  await expect(keep(page)).toBeVisible();
  await keep(page).focus();
  await page.keyboard.press("Enter");

  await expect(page.locator("#state-label")).toHaveText("Working");
  await expect(keep(page)).toBeHidden();
  await expect(pause(page)).toBeEnabled();
  await expect(pause(page)).toBeFocused();
  await expect(noNew(page)).toBeEnabled();
  expect(await page.evaluate(() => (window as unknown as { calls: string[] }).calls)).toEqual([
    "get_state",
    "keep_contributing",
  ]);
});

test("a stop that waits keeps its way back while the relay cannot be read", async ({ page }) => {
  await open(page, {
    ...waiting,
    reason: { RelayStatusUnreadable: { action: "Check that hivectl and the hive are reachable" } },
  });
  await expect(page.locator("#why")).toHaveText(
    "Forager stops contributing when the current task is done. Cannot read the relay's status; the display may be stale. Check that hivectl and the hive are reachable. To go on instead, choose Keep contributing.",
  );
  await expect(keep(page)).toBeVisible();
});

test("No new tasks alone keeps its switch, Pause and its own words", async ({ page }) => {
  await open(page, noNewTasks);
  await expect(page.locator("#why")).toHaveText(
    "Taking no new tasks; the current one will finish.",
  );
  await expect(noNew(page)).toBeEnabled();
  await expect(pause(page)).toBeEnabled();
  await expect(keep(page)).toBeHidden();
});
