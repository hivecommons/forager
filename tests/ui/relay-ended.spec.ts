import { expect, test } from "./scripted-service.ts";
import type { Page } from "@playwright/test";

// A relay beside the hive's own that ended by itself stays in the list of all
// relays, and says so on Your relays.

const relay = { status: "working", isolation: "podman", version: "6.0.0" };
const task = (issue: string) => ({
  repository: "example-org/garden-app",
  issue_or_pr: issue,
  elapsed_seconds: 540,
  progress: null,
});
const row = (name: string, more: object = {}) => ({
  name,
  mode: "Working",
  relay,
  task: task("#495"),
  reason: null,
  quota: null,
  ...more,
});
const stopped = { RelayStopped: { action: "Click Start to run it again" } };
const ended = row("docs-scan", {
  mode: "NeedsAttention",
  relay: null,
  task: null,
  reason: stopped,
});
const state = {
  mode: "Working",
  reason: null,
  hive: { hub_url: "https://hub.example", hive_name: "bees" },
  relay,
  task: task("#495"),
  quota: null,
  tool: "claude",
  setup: { consent: "Ok" },
  after_task: null,
  starting: null,
  relays: [row("bees"), row("docs-review")],
  ended: [ended],
};
const WHY =
  "The relay stopped by itself or in a terminal. It takes no tasks until you start it again.";

type Scripted = { calls: [string, unknown][] };

const open = async (page: Page, url = "/simple-view", first: object = state) => {
  await page.addInitScript((first) => {
    const calls: [string, unknown][] = [];
    let current = first as { ended: unknown[] };
    Object.assign(window, {
      calls,
      foragerTest: {
        core: {
          async invoke(command: string, args?: unknown) {
            if (command === "joined_hives")
              return [
                {
                  name: "bees",
                  active: true,
                  relays: ["docs-review", "docs-scan"],
                  relay_tools: {},
                },
              ];
            if (command === "finished_tasks") throw "Not running";
            if (command !== "get_state") calls.push([command, args ?? null]);
            if (command === "dismiss_relay") current = { ...current, ended: [] };
            return current;
          },
        },
        event: { listen: async () => () => {} },
      },
    });
  }, first);
  await page.goto(url);
};
const item = (page: Page, name: string) => page.locator(`#relay-rows li[data-relay="${name}"]`);
const calls = (page: Page) => page.evaluate(() => (window as unknown as Scripted).calls);

test("a relay that ended by itself stays in the list, and can be started or dismissed", async ({
  page,
}) => {
  await open(page);
  const scan = item(page, "docs-scan");
  await expect(scan.getByRole("heading")).toHaveText("docs-scan");
  await expect(scan.locator(".relay-card-state")).toHaveText("Needs attention");
  await expect(scan).toContainText(WHY);
  await expect(scan.getByRole("button")).toHaveText(["Start", "Dismiss"]);
  await expect(page.locator("#sidebar-state")).toHaveText("2 of 3 working");
  await expect(page.locator("#sidebar-status")).toHaveAttribute("data-kind", "attention");
  await expect(page.locator("#all-summary-title")).toHaveText("2 of 3 relays are working");
  await scan.getByRole("button", { name: "Start: docs-scan" }).click();
  await scan.getByRole("button", { name: "Dismiss: docs-scan" }).click();
  await expect(scan.locator(".relay-card-state")).toHaveText("Not running");
  await expect(scan).not.toContainText(WHY);
  await expect(scan.getByRole("button")).toHaveText(["Start"]);
  await expect(scan.getByRole("link", { name: "Settings: docs-scan" })).toBeVisible();
  await expect(page.locator("#all-summary-title")).toHaveText("2 of 3 relays are working");
  expect(await calls(page)).toEqual([
    ["start_contributing", { relay: "docs-scan" }],
    ["dismiss_relay", { relay: "docs-scan" }],
  ]);
  await expect(page.locator("#sidebar-state")).toHaveText("2 of 2 working");
});

test("it is listed also when no other relay runs", async ({ page }) => {
  const own = row("bees", { mode: "Idle", relay: null, task: null });
  const alone = { ...state, mode: "Idle", relay: null, task: null, relays: [own] };
  await open(page, "/simple-view", alone);
  await expect(item(page, "docs-scan")).toContainText(WHY);
  await expect(page.locator("#btn-stop-all")).toBeDisabled();
});

test("Your relays says why it ended", async ({ page }) => {
  await open(page, "/relays");
  await expect(page.getByText(WHY)).toBeVisible();
  await expect(page.getByText("Not started by Forager")).toHaveCount(0);
});
