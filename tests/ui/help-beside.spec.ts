import { expect, test } from "./scripted-service.ts";
import type { Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

// "Help with this page" opens the Help window beside the page, to be read
// together with it: the page itself stays as it is, also when that fails.

// The main window at its smallest.
const SMALLEST = { width: 600, height: 500 };

const hub = "https://hub.example";
const state = {
  mode: "Idle",
  reason: null,
  relay: null,
  task: null,
  quota: null,
  quota_reserve_percent: 20,
  relay_model: null,
  relays: [],
  relay_roles: {},
  hive: { hub_url: hub, hive_name: "Alpha" },
  setup: { consent: "Ok" },
};

// The page with a scripted app: `open_help` fails while `window.broken` is set,
// and each call of it is kept in `window.asked`.
const open = async (page: Page, url: string, broken = false) => {
  await page.addInitScript(
    ([state, hub, broken]) => {
      const answers: Record<string, unknown> = {
        get_state: state,
        default_hub: hub,
        list_hub_hives: [],
        joined_hives: [{ name: "Alpha", hub, active: true, disabled: false, relays: [] }],
        offered_models: { models: ["claude-opus-5-5"], all_answered: true },
        check_hive_rules: { can_start: true, why: null, accepted_models: [], min_effort: null },
        consent_statement: { points: ["A point."], confirmation: "I agree.", statement: 1 },
        open_help: null,
      };
      const app = Object.assign(window, { broken, asked: [] as unknown[] });
      Object.assign(window, {
        foragerTest: {
          core: {
            async invoke(command: string, args?: unknown) {
              if (command === "open_help") {
                app.asked.push(args);
                if (app.broken) throw "Failed to open help window: no display";
              }
              if (command in answers) return answers[command];
              throw new Error(`The test has no answer for ${command}`);
            },
          },
          event: { listen: async () => () => {} },
        },
      });
    },
    [state, hub, broken] as const,
  );
  await page.goto(url);
};

type App = { broken: boolean; asked: unknown[] };
const asked = (page: Page) => page.evaluate(() => (window as unknown as App).asked);
const setBroken = (page: Page, broken: boolean) =>
  page.evaluate((broken) => ((window as unknown as App).broken = broken), broken);

const help = (page: Page) => page.getByRole("button", { name: "Help with this page", exact: true });
const failure = (page: Page) =>
  page.getByRole("alert").filter({ hasText: "The Help window could not be opened." });

const guide = (section: string) => ({ page: "getting-started", section });
const WITH_SIDEBAR = [
  { url: "/simple-view", opens: guide("the-status-page") },
  { url: "/choose-hive", opens: guide("3-choosing-a-hive") },
  { url: "/preferences", opens: guide("preferences") },
  { url: "/relays", opens: guide("running-more-than-one-relay") },
];
const WITHOUT_SIDEBAR = [
  { url: "/first-run", opens: guide("1-setup-checks") },
  { url: "/consent", opens: guide("2-consent-what-forager-will-do") },
  { url: "/permissions", opens: { page: "permissions", section: null } },
];

for (const { url, opens } of WITH_SIDEBAR) {
  test(`Help with this page on ${url} opens the Help window and leaves the page`, async ({
    page,
  }) => {
    await open(page, url);
    await help(page).click();
    await expect.poll(() => asked(page)).toEqual([opens]);
    // `asked` would be empty again on a page loaded anew.
    await help(page).click();
    await expect.poll(() => asked(page)).toEqual([opens, opens]);
    await expect(page).toHaveURL(new RegExp(`${url}$`));
    await expect(failure(page)).toHaveCount(0);
  });
}

test("what is typed on Hives stays when Help is opened, and when it cannot be", async ({
  page,
}) => {
  await open(page, "/choose-hive");
  const address = page.getByLabel("Hub", { exact: true });
  await expect(address).toHaveValue(hub);
  await address.fill("https://typed.example");
  await help(page).click();
  await expect.poll(async () => (await asked(page)).length).toBe(1);
  await expect(address).toHaveValue("https://typed.example");

  await setBroken(page, true);
  await help(page).click();
  await expect(failure(page)).toBeVisible();
  await expect(address).toHaveValue("https://typed.example");
});

for (const { url, sidebar } of [
  ...WITH_SIDEBAR.map(({ url }) => ({ url, sidebar: true })),
  ...WITHOUT_SIDEBAR.map(({ url }) => ({ url, sidebar: false })),
]) {
  test(`${url} says that the Help window could not be opened`, async ({ page }) => {
    await page.setViewportSize(SMALLEST);
    await open(page, url, true);
    await help(page).click();
    const next = sidebar
      ? "Choose Help in the sidebar to read it here."
      : "Press the button to try again.";
    await expect(failure(page)).toHaveText(`The Help window could not be opened. ${next}`);
    await expect(failure(page)).toBeInViewport({ ratio: 1 });
    await expect(page).toHaveURL(new RegExp(`${url}$`));

    // Said once, however often it fails, and gone when Help opens.
    await help(page).click();
    await expect.poll(async () => (await asked(page)).length).toBe(2);
    await expect(failure(page)).toHaveCount(1);
    for (const colorScheme of ["light", "dark"] as const) {
      await page.emulateMedia({ colorScheme });
      const results = await new AxeBuilder({ page })
        .include(".page-header + [role=alert]")
        .analyze();
      expect(results.violations, `in the ${colorScheme} scheme`).toEqual([]);
    }
    await setBroken(page, false);
    await help(page).click();
    await expect(failure(page)).toHaveCount(0);
  });
}
