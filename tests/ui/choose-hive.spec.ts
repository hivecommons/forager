import { expect, test } from "@playwright/test";

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    const hub = "https://hub.example";
    const hives = ["Alpha", "Beta", "Gamma"];
    const joined: string[] = [];
    const state = {
      mode: "Idle",
      reason: null,
      relay: null,
      setup: { consent: "Ok" },
      hive: null,
    };
    Object.assign(window, {
      __TAURI__: {
        core: {
          async invoke(command: string, args: { hive: string }) {
            switch (command) {
              case "get_state":
                return state;
              case "default_hub":
                return hub;
              case "list_hub_hives":
                return hives.map((name) => ({
                  name,
                  description: null,
                  open_work: 3,
                  hub_url: hub,
                  needs_access: true,
                  joined: false,
                }));
              case "joined_hives":
                return joined.map((name) => ({ name, hub, active: true, disabled: false }));
              case "join_hive":
                joined.push(args.hive);
                return { ...state, hive: { hub_url: hub, hive_name: args.hive } };
              case "open_hive_list":
                // Simulate adding a different hive while Forager is in the background.
                joined.push("Alpha");
                return;
              default:
                throw new Error(`Unexpected Tauri command: ${command}`);
            }
          },
        },
        event: { listen: async () => () => {} },
      },
    });
  });
  await page.goto("/choose-hive.html");
});

test("keeps focus on the same access button when the window regains focus", async ({ page }) => {
  const beta = page
    .locator("#hives li")
    .filter({ has: page.getByRole("heading", { name: "Beta" }) });
  const request = beta.getByRole("button", { name: "Request access in the browser" });
  await request.focus();
  await page.keyboard.press("Enter");
  await expect(page.getByRole("status")).toContainText("come back to join");

  await page.evaluate(() => window.dispatchEvent(new Event("focus")));

  await expect(page.getByRole("button", { name: "Work for Alpha" })).toBeVisible();
  await expect(request).toBeFocused();
});

test("focuses the joined hive heading when its Join button becomes disabled", async ({ page }) => {
  await page.getByRole("button", { name: "Join Beta" }).focus();
  await page.keyboard.press("Enter");

  await expect(page.getByRole("button", { name: "Chosen" })).toBeDisabled();
  await expect(page.getByRole("heading", { name: "Beta" })).toBeFocused();
  await expect(page.getByRole("status")).toHaveText("Joined Beta.");
});
