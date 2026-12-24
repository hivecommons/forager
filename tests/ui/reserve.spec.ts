import { expect, test } from "@playwright/test";
import type { Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

// The answer the service gives to a save it cannot make, in the words and with
// the code it uses.
const refusal = "Permission denied (os error 13) (command_failed)";

const reserveBox = (page: Page) => page.getByLabel("Keep for myself");

interface Service {
  // The share kept for the contributor, as the service has it saved.
  reserve: number;
  // The status of the hive's relay, or null when none runs.
  relay?: string | null;
  // Whether every save is refused.
  refuse?: boolean;
}

// Opens the choose-hive page on a scripted service with one hive, Alpha,
// chosen. As the real service does, its state carries the saved share in
// `quota_reserve_percent`, whether or not a relay runs, and has no quota
// reading while none does.
async function open(page: Page, service: Service): Promise<void> {
  await page.addInitScript(
    ({ service, refusal }) => {
      const hub = "https://hub.example";
      let reserve = service.reserve;
      // The arguments of every save the page asked for, in order.
      const saves: unknown[] = [];
      const handlers: ((event: { payload: unknown }) => void)[] = [];
      const state = () => ({
        mode: "Idle",
        reason: null,
        relay: service.relay ? { isolation: "podman", status: service.relay } : null,
        quota: null,
        quota_reserve_percent: reserve,
        setup: { consent: "Ok" },
        hive: { hub_url: hub, hive_name: "Alpha" },
      });
      Object.assign(window, {
        saves,
        // The share is changed from somewhere else, and the service sends its
        // state to the window.
        sendReserve(percent: number) {
          reserve = percent;
          for (const handler of handlers) handler({ payload: state() });
        },
        __TAURI__: {
          core: {
            async invoke(command: string, args: { quotaReservePercent: number }) {
              switch (command) {
                case "get_state":
                  return state();
                case "default_hub":
                  return hub;
                case "list_hub_hives":
                  return [
                    { name: "Alpha", description: null, open_work: 3, hub_url: hub, joined: true },
                  ];
                case "joined_hives":
                  return [{ name: "Alpha", hub, active: true, disabled: false }];
                case "update_settings":
                  saves.push(args);
                  if (service.refuse) throw refusal;
                  reserve = args.quotaReservePercent;
                  return state();
                default:
                  throw new Error(`The test has no answer for ${command}`);
              }
            },
          },
          event: {
            async listen(event: string, handler: (event: { payload: unknown }) => void) {
              if (event === "forager://state") handlers.push(handler);
              return () => {};
            },
          },
        },
      });
    },
    { service, refusal },
  );
  await page.goto("/choose-hive.html");
  // The page has finished loading: it listens for the service's state.
  await expect(page.getByRole("status")).toHaveText("1 hives on this hub.");
  await expect(reserveBox(page)).toBeVisible();
}
const saves = (page: Page) =>
  page.evaluate(() => (window as unknown as { saves: unknown[] }).saves);
const sendReserve = (page: Page, percent: number) =>
  page.evaluate(
    (percent) =>
      (window as unknown as { sendReserve: (percent: number) => void }).sendReserve(percent),
    percent,
  );

test("the share kept for the contributor is shown before a start and can be changed", async ({
  page,
}) => {
  await open(page, { reserve: 20 });
  const box = reserveBox(page);
  await expect(box).toHaveValue("20");
  await expect(box.locator("option")).toHaveText(["0%", "10%", "20%", "30%", "40%", "50%"]);
  // What the choice does, and that 0% still waits once nothing is left.
  await expect(box).toHaveAccessibleDescription(
    "Forager stops taking tasks when this much of your usage is left. With 0%, it takes tasks until none is left, then waits for your usage to reset.",
  );

  await box.selectOption("0%");

  await expect(page.locator("#reserve-status")).toHaveText("Saved: Forager keeps 0% for you.");
  await expect(box).toHaveValue("0");
  expect(await saves(page)).toEqual([{ quotaReservePercent: 0 }]);
});

test("a saved share that is not one of the choices is shown", async ({ page }) => {
  await open(page, { reserve: 35 });
  const box = reserveBox(page);
  await expect(box).toHaveValue("35");
  await expect(box.locator("option")).toHaveText(["0%", "10%", "20%", "30%", "35%", "40%", "50%"]);

  // One changed from somewhere else is shown too.
  await sendReserve(page, 5);
  await expect(box).toHaveValue("5");
  expect(await saves(page)).toEqual([]);
});

test("a share that cannot be saved is said once and the saved one is shown again", async ({
  page,
}) => {
  await open(page, { reserve: 20, refuse: true });
  const box = reserveBox(page);
  await box.selectOption("50%");

  const why = "Permission denied (os error 13)";
  await expect(page.locator("#reserve-status")).toHaveText(
    `Could not save what to keep for yourself: ${why}`,
  );
  await expect(box).toHaveValue("20");
  const shown = await page.locator("main").innerText();
  expect(shown.split(why)).toHaveLength(2);
  expect(shown).not.toContain("command_failed");
  expect(await saves(page)).toEqual([{ quotaReservePercent: 50 }]);
});

test("a change made while a relay runs says what it does to that relay", async ({ page }) => {
  await open(page, { reserve: 20, relay: "ready" });
  await reserveBox(page).selectOption("40%");

  await expect(page.locator("#reserve-status")).toHaveText(
    "Saved: Forager keeps 40% for you. The relay running now follows this at once, unless it was started with a higher share: then it keeps that share until it is stopped and started again.",
  );
});

test("a change made after the relay stopped says nothing about a running relay", async ({
  page,
}) => {
  await open(page, { reserve: 20, relay: "stopped" });
  await reserveBox(page).selectOption("10%");

  await expect(page.locator("#reserve-status")).toHaveText("Saved: Forager keeps 10% for you.");
});

for (const colorScheme of ["dark", "light"] as const) {
  test.describe(`${colorScheme} scheme`, () => {
    test.use({ colorScheme });

    test(`${colorScheme} scheme: "Keep for myself" and its texts are readable`, async ({
      page,
    }) => {
      await open(page, { reserve: 20, relay: "ready" });
      await reserveBox(page).selectOption("40%");
      await expect(page.locator("#reserve-status")).toContainText("Saved");
      // No rule gives the page itself a background. Naming the colour the
      // browser paints lets axe measure against it.
      await page.addStyleTag({ content: ":root { background-color: Canvas; }" });

      const results = await new AxeBuilder({ page })
        .withRules(["color-contrast", "select-name"])
        .include(".choice")
        .analyze();
      expect(results.violations).toEqual([]);
      // axe measured the hint and the status line, and did not skip them.
      const measured = results.passes.flatMap((rule) => rule.nodes.map((node) => node.target[0]));
      expect(measured).toEqual(expect.arrayContaining(["#reserve-hint", "#reserve-status"]));
    });
  });
}
