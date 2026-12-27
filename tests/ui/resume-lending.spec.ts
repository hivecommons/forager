import { expect, test } from "@playwright/test";

// After a restart the Status page says which relays "Resume lending" starts
// again, and one press asks the service for all of them.
test("Resume lending asks for every relay that ran until the restart", async ({ page }) => {
  await page.addInitScript(() => {
    const state = {
      mode: "NeedsAttention",
      reason: {
        LendingPausedAfterRestart: {
          action: "Resume lending on the Status page starts bees and docs again",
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
            return state;
          },
        },
        event: { listen: async () => () => {} },
      },
    });
  });
  await page.goto("/simple-view");
  await expect(page.locator("#why")).toHaveText(
    "Lending is paused after a restart. Resume lending on the Status page starts bees and docs again.",
  );
  await page.getByRole("link", { name: "Resume lending" }).click();
  await expect
    .poll(() => page.evaluate(() => (window as unknown as { calls: unknown[] }).calls))
    .toEqual([{ resume: true }]);
});

test("Resume lending says that it starts after a named relay was started", async ({ page }) => {
  await page.addInitScript(() => {
    const paused = {
      mode: "NeedsAttention",
      reason: {
        LendingPausedAfterRestart: {
          action: "Resume lending on the Status page starts bees again",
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
            // The start that "Resume lending" asks for stays on its way.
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
  await page.getByRole("link", { name: "Resume lending" }).click();
  await expect(page.locator("#why")).toHaveText("Starting the relay. This can take a minute.");
});
