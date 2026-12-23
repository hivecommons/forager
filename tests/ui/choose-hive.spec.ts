import { expect, test, type Page } from "@playwright/test";

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    const hub = "https://hub.example";
    const hives = ["Alpha", "Beta", "Gamma"];
    const joined: string[] = [];
    // Role changes and starts, in the order the page asked for them.
    const calls: string[] = [];
    const state = {
      mode: "Idle",
      reason: null,
      relay: null,
      setup: { consent: "Ok" },
      hive: null,
    };
    Object.assign(window, {
      calls,
      __TAURI__: {
        core: {
          async invoke(command: string, args: { hive: string; role?: string | null }) {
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
              case "check_hive_rules":
                // Each hive accepts one model, named after the hive.
                return {
                  can_start: true,
                  why: null,
                  accepted_models: [`${args.hive}-model`],
                  min_effort: null,
                };
              case "set_relay_role":
                calls.push(`role ${args.role}`);
                if (args.role?.includes(" ")) throw "not a role name";
                return {
                  ...state,
                  hive: { hub_url: hub, hive_name: joined.at(-1) },
                  relay_role: args.role,
                };
              case "start_contributing":
                calls.push("start");
                // Refused, so the page stays open for the test to read.
                throw "refused by the test";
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

test("checks the chosen model and effort again for a newly chosen hive", async ({ page }) => {
  const start = page.getByRole("button", { name: "Start", exact: true });
  await page.getByRole("button", { name: "Join Alpha" }).click();
  await expect(page.getByRole("status")).toHaveText("Joined Alpha.");
  const model = page.getByLabel("Model");
  await model.fill("example-model");
  await model.blur();
  await expect(page.locator("#rules")).toHaveText("This hive accepts: Alpha-model.");
  await expect(start).toBeEnabled();

  await page.getByRole("button", { name: "Join Beta" }).click();
  await expect(page.getByRole("status")).toHaveText("Joined Beta.");

  await expect(model).toHaveValue("example-model");
  await expect(page.locator("#start-why")).toHaveText("");
  await expect(page.locator("#rules")).toHaveText("This hive accepts: Beta-model.");
  await expect(start).toBeEnabled();
});

const calls = (page: Page) => page.evaluate(() => (window as unknown as { calls: string[] }).calls);

test("saves a typed agent role, and clearing the box goes back to no role", async ({ page }) => {
  await page.getByRole("button", { name: "Join Alpha" }).click();
  const role = page.getByLabel("Agent role");
  await expect(role).toHaveValue("");
  await role.fill("Reviewer");
  await role.blur();
  await expect(page.locator("#role-status")).toHaveText(
    'The relay will ask the hive for the role "reviewer".',
  );

  await role.fill("");
  await role.blur();
  await expect(page.locator("#role-status")).toHaveText("No role: the relay takes general work.");
  expect(await calls(page)).toEqual(["role reviewer", "role null"]);
});

test("Start without a role sets none", async ({ page }) => {
  await page.getByRole("button", { name: "Join Alpha" }).click();
  await page.getByLabel("Model").fill("Alpha-model");
  await page.getByLabel("Model").blur();
  await page.getByRole("button", { name: "Start", exact: true }).click();
  await expect(page.getByRole("status")).toHaveText("Could not start: refused by the test");
  expect(await calls(page)).toEqual(["start"]);
});

test("a role that cannot be saved stops the start and says why", async ({ page }) => {
  await page.getByRole("button", { name: "Join Alpha" }).click();
  await page.getByLabel("Model").fill("Alpha-model");
  await page.getByLabel("Model").blur();
  await page.getByLabel("Agent role").fill("two words");
  await page.getByRole("button", { name: "Start", exact: true }).click();
  await expect(page.locator("#role-status")).toHaveText("Could not save the role: not a role name");
  await expect(page.getByRole("button", { name: "Start", exact: true })).toBeEnabled();
  expect(await calls(page)).not.toContain("start");
});

test("links back to the setup checklist", async ({ page }) => {
  const link = page.getByRole("link", { name: "Check your setup again" });
  await expect(link).toBeVisible();

  await link.click();

  await expect(page.getByRole("heading", { name: "Welcome to Forager" })).toBeVisible();
});
