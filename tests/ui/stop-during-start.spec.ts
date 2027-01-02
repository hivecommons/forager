import { expect, test } from "./scripted-service.ts";

// "Stop all" can be pressed while a start pressed on the same page still checks
// the setup: the app then has the stop first, and the start after it.
test("Stop all can be pressed while a start is on its way", async ({ page }) => {
  const row = (name: string, more: object = {}) => ({
    name,
    mode: "Idle",
    relay: { status: "idle", isolation: "podman", version: "6.0.0" },
    task: null,
    reason: null,
    quota: null,
    ...more,
  });
  const ended = row("docs", { relay: null, reason: { RelayStopped: { action: "Start again" } } });
  const state = {
    ...row("bees"),
    hive: { hub_url: "https://hub.example", hive_name: "bees" },
    tool: "claude",
    setup: { consent: "Ok" },
    after_task: null,
    starting: null,
    relays: [row("bees"), row("scan")],
    ended: [ended],
  };
  await page.addInitScript((state) => {
    const calls: unknown[] = [];
    Object.assign(window, {
      calls,
      foragerTest: {
        core: {
          async invoke(command: string, args?: unknown) {
            if (command === "joined_hives")
              return [{ name: "bees", active: true, relay_tools: {} }];
            if (command === "finished_tasks") throw "Not running";
            if (command !== "get_state") calls.push([command, args ?? null]);
            // The checks take their time.
            if (command === "start_contributing") return new Promise(() => {});
            return state;
          },
        },
        event: { listen: async () => () => {} },
      },
    });
  }, state);
  await page.goto("/simple-view");
  await page
    .locator('#relay-rows li[data-relay="docs"]')
    .getByRole("button", { name: /start/i })
    .click();
  await page.getByRole("button", { name: "Stop all" }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByRole("button", { name: "Stop", exact: true }).click();
  expect(await page.evaluate(() => (window as unknown as { calls: unknown[] }).calls)).toEqual([
    ["start_contributing", { relay: "docs" }],
    ["quit", { finishFirst: false }],
  ]);
});
