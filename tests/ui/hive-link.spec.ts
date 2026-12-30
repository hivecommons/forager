import { readFileSync } from "node:fs";
import { expect, test } from "@playwright/test";
import type { Page } from "@playwright/test";

// A link that opens Forager at a hive (#798, Part 2): the Hives page asks
// the hive the link names and shows it, as when its address is typed there,
// and the pages on the way to it — Welcome and the consent statement, the
// first time — keep the hive named. The link only points: nothing is
// joined, agreed, started or changed by it.

const BEES = "https://hive.garden.example";
const LINKED = `/choose-hive?hive=${encodeURIComponent(BEES)}`;

// The statement in the app's own words, as ui/consent.html shows it: the
// consent page's test keeps the two the same.
const [, SECTION] = readFileSync("docs/getting-started.md", "utf8").split(/^## \d\. Consent: .+$/m);
const POINTS = [...SECTION.split(/^## /m)[0].matchAll(/^\d\. (.+)$/gm)].map((match) => match[1]);
const CONFIRMATION = SECTION.match(/^\*"(.+)"\*$/m)![1];
const STATEMENT = { points: POINTS, confirmation: CONFIRMATION, statement: 7 };

type Call = [command: string, args: Record<string, unknown> | undefined];
type Script = { calls: Call[]; answers: Record<string, unknown> };

// The Hives page over a scripted service, at the address a link opens. An
// answer that is a text is a failure.
const openHives = async (page: Page, answers: Record<string, unknown> = {}) => {
  await page.addInitScript(
    ({ answers }) => {
      const calls: Call[] = [];
      const all: Record<string, unknown> = {
        default_hub: "https://hub.example",
        list_hub_hives: [],
        joined_hives: [],
        offered_models: { models: ["claude-opus-5-5"], all_answered: true },
        check_hive_rules: { can_start: true, why: null, accepted_models: [], min_effort: null },
        ...answers,
      };
      Object.assign(window, {
        calls,
        answers: all,
        __TAURI__: {
          core: {
            async invoke(command: string, args: Record<string, unknown> = {}) {
              calls.push([command, args]);
              if (typeof all[command] === "string" && command !== "default_hub") throw all[command];
              if (all[command] !== undefined) return all[command];
              throw new Error(`The test has no answer for ${command}`);
            },
          },
          event: { listen: async () => () => {} },
        },
      });
    },
    { answers },
  );
  await page.goto(LINKED);
};

const state = (hive: object | null) => ({
  mode: "Idle",
  reason: null,
  relay: null,
  task: null,
  quota_reserve_percent: 20,
  relay_model: { model: "claude-opus-5-5", effort: "high" },
  setup: { consent: "Ok" },
  hive,
});

// What the consent page reads: the hive chosen, and whether the statement
// was agreed to.
const consentState = (consent: unknown) => ({
  hive: null,
  setup: { consent },
});
const MISSING = { Missing: { fix: "Agree to the statement." } };

const found = {
  name: "garden",
  shown: BEES,
  address: `ws${BEES.slice(4)}/contribute`,
  http: false,
  accepted: false,
  joined: false,
  name_taken: null,
  open_work: 5,
  description: "Bees in a garden.",
};

const calls = async (page: Page, ...commands: string[]) =>
  (await page.evaluate(() => (window as unknown as Script).calls)).filter(([command]) =>
    commands.includes(command),
  );

const section = (page: Page) => page.getByRole("region", { name: "Join a hive by its address" });

test("the hive a link named is asked and shown, and joining stays the contributor's act", async ({
  page,
}) => {
  await openHives(page, { find_hive: found });

  await expect(section(page).getByRole("heading", { name: "garden", exact: true })).toBeFocused();
  await expect(section(page).locator("code")).toHaveText(BEES);
  await expect(section(page).getByRole("button", { name: "Join", exact: true })).toBeVisible();
  // The address is there, as if it was typed.
  await expect(section(page).getByLabel("Address")).toHaveValue(BEES);
  // The link only points: the hive was asked, and nothing else was done.
  expect(await calls(page, "find_hive", "join_hive", "give_consent")).toEqual([
    ["find_hive", { address: BEES }],
  ]);
});

test("a link whose hive does not answer gets the page's message, and nothing else happens", async ({
  page,
}) => {
  await openHives(page, { find_hive: "That address did not answer." });

  await expect(section(page).locator("#address-note")).toHaveText(
    "The link did not lead to a hive: That address did not answer.",
  );
  await expect(section(page).locator("#address-note")).toHaveClass(/text-danger/);
  await expect(section(page).getByRole("button", { name: "Join", exact: true })).toHaveCount(0);
  expect(await calls(page, "join_hive", "give_consent")).toEqual([]);
});

test("a page no link reached asks nothing", async ({ page }) => {
  await openHives(page, { find_hive: found });
  await page.goto("/choose-hive");

  expect(await calls(page, "find_hive")).toEqual([]);
});

// The consent page with a scripted service, at the address the Welcome page
// of a link leads to.
const openConsent = async (
  page: Page,
  answers: Record<string, unknown> = {},
  address = `/consent?from=welcome&hive=${encodeURIComponent(BEES)}`,
) => {
  await page.addInitScript(
    ({ answers }) => {
      const calls: Call[] = [];
      const all: Record<string, unknown> = {
        consent_statement: STATEMENT,
        get_state: consentState(MISSING),
        ...answers,
      };
      Object.assign(window, {
        calls,
        __TAURI__: {
          core: {
            async invoke(command: string, args: Record<string, unknown> = {}) {
              calls.push([command, args]);
              if (typeof all[command] === "string") throw all[command];
              if (all[command] !== undefined) return all[command];
              throw new Error(`The test has no answer for ${command}`);
            },
          },
          event: { listen: async () => () => {} },
        },
      });
    },
    { answers },
  );
  await page.goto(address);
};

test("the statement comes first, and the hive is still named after it", async ({ page }) => {
  // Where the page leads, kept as the address it asked for: the test's
  // server redirects the `.html` address and drops its query string, so the
  // navigation is stopped here and read instead.
  const opened: string[] = [];
  await page.route(/\/(choose-hive|first-run)/, async (route) => {
    const asked = route.request().url();
    opened.push(new URL(asked).pathname + new URL(asked).search);
    await route.abort();
  });
  await openConsent(page, { give_consent: consentState("Ok") });
  const bar = page.locator(".action-bar");

  await page.getByRole("checkbox", { name: CONFIRMATION, exact: true }).check();
  await bar.getByRole("button", { name: "Continue", exact: true }).click();
  await expect
    .poll(() => opened)
    .toContain(`/choose-hive.html?hive=${encodeURIComponent(BEES)}`);

  // Back, without agreeing, leads to Welcome with the hive still named.
  await page.goto(`/consent?from=welcome&hive=${encodeURIComponent(BEES)}`);
  await page.getByRole("button", { name: "Back", exact: true }).click();
  await expect
    .poll(() => opened)
    .toContain(`/first-run.html?hive=${encodeURIComponent(BEES)}`);
});

// The Welcome page with a scripted service whose checks all pass.
const openWelcome = async (page: Page, address: string) => {
  await page.addInitScript(() => {
    const calls: Call[] = [];
    Object.assign(window, {
      calls,
      __TAURI__: {
        core: {
          async invoke(command: string, args: Record<string, unknown> = {}) {
            calls.push([command, args]);
            switch (command) {
              case "get_state":
                return state(null);
              case "run_setup_checks_cmd":
                return {
                  container_runtime: "Ok",
                  hivectl: "Ok",
                  github_signin: "Ok",
                  claude_signin: "Ok",
                  github_browser_signin: true,
                  claude_browser_signin: true,
                };
              default:
                throw new Error(`The test has no answer for ${command}`);
            }
          },
        },
        event: { listen: async () => () => {} },
      },
    });
  });
  await page.goto(address);
};

test("Welcome passes the hive on to the page that comes after it", async ({ page }) => {
  await openWelcome(page, `/first-run?hive=${encodeURIComponent(BEES)}`);
  const goOn = page.getByRole("button", { name: "Continue" });
  await expect(goOn).toBeEnabled();

  await goOn.click();
  await expect
    .poll(() => calls(page, "proceed_to_consent"))
    .toEqual([["proceed_to_consent", { hive: BEES }]]);
});

test("Welcome without a link asks for the page as it did before", async ({ page }) => {
  await openWelcome(page, "/first-run");
  const goOn = page.getByRole("button", { name: "Continue" });
  await expect(goOn).toBeEnabled();

  await goOn.click();
  await expect
    .poll(() => calls(page, "proceed_to_consent"))
    .toEqual([["proceed_to_consent", undefined]]);
});
