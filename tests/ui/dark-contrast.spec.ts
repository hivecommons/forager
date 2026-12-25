import { expect, test } from "@playwright/test";
import type { Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

// The pages follow the desktop's colour scheme (`color-scheme: light dark` in
// ui/styles.css). Every test here reads its page in the dark scheme.
test.use({ colorScheme: "dark" });

// A scripted app. A command answers with the value given for it in `answers`,
// never answers when it is in `unanswered`, and fails otherwise.
const open = async (
  page: Page,
  url: string,
  answers: Record<string, unknown>,
  unanswered: string[] = [],
) => {
  await page.addInitScript(
    ({ answers, unanswered }) => {
      Object.assign(window, {
        __TAURI__: {
          core: {
            async invoke(command: string) {
              if (unanswered.includes(command)) return new Promise(() => {});
              if (command in answers) return answers[command];
              throw new Error(`The test has no answer for ${command}`);
            },
          },
          event: { listen: async () => () => {} },
        },
      });
    },
    { answers, unanswered },
  );
  await page.goto(url);
};

// The text on the page that is below the WCAG AA contrast ratio, one line for
// each pair of colours: "<text colour> on <background> is <ratio>:1, first at
// <element>".
const lowContrast = async (page: Page) => {
  // A card that changes state fades to its new colours. Wait for that to end:
  // in the middle of it axe reads a blend of the two colours.
  await page.evaluate(() =>
    Promise.all(
      document
        .getAnimations()
        .filter((animation) => animation instanceof CSSTransition)
        .map((animation) => animation.finished),
    ),
  );
  // No rule gives the page itself a background, so the browser paints its own
  // (`Canvas`, dark in the dark scheme) and axe takes the page to be white.
  // Naming that colour paints nothing new and lets axe measure against it.
  await page.addStyleTag({ content: ":root { background-color: Canvas; }" });
  // Buttons are left out. The browser paints them with its own dark face, and
  // axe reads their `background-color` instead, which is not that face.
  const results = await new AxeBuilder({ page })
    .withRules(["color-contrast"])
    .exclude("button")
    .analyze();
  const pairs = new Map<string, string>();
  for (const node of results.violations.flatMap((violation) => violation.nodes)) {
    const { fgColor, bgColor, contrastRatio } = node.any[0].data;
    const pair = `${fgColor} on ${bgColor} is ${contrastRatio}:1`;
    if (!pairs.has(pair)) pairs.set(pair, `${pair}, first at ${node.target.join(" ")}`);
  }
  return [...pairs.values()].sort();
};

const idle = {
  mode: "Idle",
  reason: null,
  hive: null,
  relay: null,
  task: null,
  quota: null,
  setup: { consent: "Ok" },
};

const setupChecks = {
  container_runtime: "Ok",
  hivectl: {
    Missing: {
      fix: "Install hivectl (see https://github.com/hivecommons/forager/blob/main/README.md#what-forager-needs-on-the-host), then restart Forager.",
    },
  },
  github_signin: "Ok",
  claude_signin: "Ok",
  github_browser_signin: true,
  claude_browser_signin: true,
};

test("dark scheme: the Welcome screen is readable while the checks run", async ({ page }) => {
  await open(page, "/first-run", { get_state: idle }, ["run_setup_checks_cmd"]);
  await expect(page.locator("#check-claude-code .check-status")).toHaveText("Checking…");

  expect(await lowContrast(page)).toEqual([]);
});

test("dark scheme: the Welcome screen is readable with passed and failed checks", async ({
  page,
}) => {
  await open(page, "/first-run", { get_state: idle, run_setup_checks_cmd: setupChecks });
  await expect(page.locator("#continue-hint")).toHaveText("Fix the following to continue: hivectl");
  await expect(page.locator("#check-container-runtime .check-status")).toHaveText("Ready");
  await expect(page.locator("#check-hivectl .check-status")).toHaveText("Missing");

  expect(await lowContrast(page)).toEqual([]);
});

test("dark scheme: the Permissions screen is readable with its details open", async ({ page }) => {
  await open(page, "/permissions", {});
  await page.evaluate(() => {
    for (const details of document.querySelectorAll("details")) details.open = true;
  });
  await expect(page.locator(".permission-details li").first()).toBeVisible();

  expect(await lowContrast(page)).toEqual([]);
});

test("dark scheme: Choose a hive is readable with a joined hive that cannot start yet", async ({
  page,
}) => {
  const hub = "https://hub.example";
  await open(page, "/choose-hive", {
    get_state: {
      ...idle,
      hive: { hub_url: hub, hive_name: "Alpha" },
      setup: { consent: { Missing: { fix: "Agree to the statement." } } },
    },
    default_hub: hub,
    list_hub_hives: [
      {
        name: "Alpha",
        description: null,
        open_work: 3,
        hub_url: hub,
        needs_access: false,
        joined: true,
      },
      {
        name: "Beta",
        description: null,
        open_work: 3,
        hub_url: hub,
        needs_access: true,
        joined: false,
      },
    ],
    joined_hives: [{ name: "Alpha", hub, active: true, disabled: false }],
  });
  await expect(page.getByRole("heading", { name: "Beta" })).toBeVisible();
  await expect(page.locator("#start-why")).toHaveText(
    "Read and agree to the statement about what Forager will do first.",
  );

  expect(await lowContrast(page)).toEqual([]);
});

test("dark scheme: the Simple View is readable when the service does not answer", async ({
  page,
}) => {
  await open(page, "/simple-view", {});
  await expect(page.locator("#state-label")).toHaveText("Not connected");
  await expect(page.locator("#connection-error")).toContainText("The test has no answer");

  expect(await lowContrast(page)).toEqual([]);
});
