import { expect, test } from "@playwright/test";

// After a restart the Status page says which relays "Start again" starts
// again, and one press asks the service for all of them.
test("Start again asks for every relay that ran until the restart", async ({ page }) => {
  await page.addInitScript(() => {
    const state = {
      mode: "NeedsAttention",
      reason: {
        LendingPausedAfterRestart: {
          action: "Start again on the Status page starts bees and docs",
          several: true,
        },
      },
      hive: { hub_url: "https://hub.example", hive_name: "bees" },
      relay: null,
      task: null,
      quota: null,
    };
    const calls: unknown[] = [];
    Object.assign(window, {
      calls,
      __TAURI__: {
        core: {
          async invoke(command: string, args?: unknown) {
            if (command === "start_contributing") calls.push(args ?? null);
            if (command === "finished_tasks") throw new Error("Not running");
            if (command === "joined_hives") return [];
            return state;
          },
        },
        event: { listen: async () => () => {} },
      },
    });
  });
  await page.goto("/simple-view");
  await expect(page.locator("#why")).toHaveText(
    "Your relays have not started again. Start again on the Status page starts bees and docs.",
  );
  await page.getByRole("link", { name: "Start again" }).click();
  await expect
    .poll(() => page.evaluate(() => (window as unknown as { calls: unknown[] }).calls))
    .toEqual([{ resume: true }]);
});

test("Start again says that it starts after a named relay was started", async ({ page }) => {
  await page.addInitScript(() => {
    const paused = {
      mode: "NeedsAttention",
      reason: {
        LendingPausedAfterRestart: {
          action: "Start again on the Status page starts bees",
        },
      },
      hive: { hub_url: "https://hub.example", hive_name: "bees" },
      relay: null,
      task: null,
      quota: null,
    };
    const docs = {
      name: "docs",
      mode: "NeedsAttention",
      relay: null,
      task: null,
      reason: { RelayStopped: { action: "Click Start to run it again" } },
      quota: null,
    };
    let current: unknown = { ...paused, mode: "Idle", reason: null, relays: [], ended: [docs] };
    Object.assign(window, {
      __TAURI__: {
        core: {
          async invoke(command: string, args?: { resume?: boolean }) {
            if (command === "finished_tasks") throw new Error("Not running");
            if (command === "joined_hives") return [];
            // The start that "Start again" asks for stays on its way.
            if (args?.resume) return new Promise(() => {});
            // The service was started again after the start of the named relay.
            if (command === "start_contributing") current = paused;
            return current;
          },
        },
        event: { listen: async () => () => {} },
      },
    });
  });
  await page.goto("/simple-view");
  await page.getByRole("button", { name: "Start: docs" }).click();
  await page.getByRole("link", { name: "Start again" }).click();
  await expect(page.locator("#why")).toHaveText("Starting the relay. This can take a minute.");
});
