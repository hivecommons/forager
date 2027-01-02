import { expect, test } from "./scripted-service.ts";

// A scripted service and app. The hub lists a hive under the name
// "hivecommons-hive". hivectl already has a profile for that hive's address
// under another name, "hivecommons", so the service answers a join with the
// profile's name.
test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    const hub = "https://hub.example";
    const address = "wss://hivecommons.example/contribute";
    const state = {
      mode: "Idle",
      reason: null,
      relay: null,
      setup: { consent: "Ok" },
      hive: null,
    };
    Object.assign(window, {
      foragerTest: {
        core: {
          async invoke(command: string) {
            switch (command) {
              case "get_state":
                return state;
              case "default_hub":
                return hub;
              case "list_hub_hives":
                return [
                  {
                    name: "hivecommons-hive",
                    title: "hivecommons hive",
                    description: null,
                    open_work: 3,
                    hub_url: address,
                    joined: true,
                  },
                  {
                    name: "wasps",
                    title: "Wasps",
                    description: null,
                    open_work: 1,
                    hub_url: "wss://wasps.example/contribute",
                    joined: false,
                  },
                ];
              case "joined_hives":
                return [{ name: "hivecommons", hub: address, active: true, disabled: false }];
              case "join_hive":
                return { ...state, hive: { hub_url: address, hive_name: "hivecommons" } };
              case "check_hive_rules":
                return { can_start: true, why: null, accepted_models: [], min_effort: null };
              default:
                throw new Error(`Unexpected Forager command: ${command}`);
            }
          },
        },
        event: { listen: async () => () => {} },
      },
    });
  });
  await page.goto("/choose-hive.html");
});

test("a hive whose hivectl profile has another name reads Chosen once it is chosen", async ({
  page,
}) => {
  const card = page
    .locator("#hives li")
    .filter({ has: page.getByRole("heading", { name: "hivecommons hive" }) });
  await card.getByRole("button", { name: "Work for hivecommons hive" }).click();
  // The join has been answered.
  await expect(page.getByRole("status")).toHaveText(/^Joined /);

  await expect(card.getByRole("button")).toHaveText("Chosen");
  await expect(card.getByRole("button")).toBeDisabled();
  await expect(page.getByRole("button", { name: "Join Wasps" })).toBeEnabled();
});

test("joining says the name the service answered with", async ({ page }) => {
  await page.getByRole("button", { name: "Work for hivecommons hive" }).click();

  await expect(page.getByRole("status")).toHaveText("Joined hivecommons.");
});
