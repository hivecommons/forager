import { expect, test } from "@playwright/test";
import type { Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

// "Help with this page": every page has a button for the help page and the
// section that describe that page. A page with the sidebar goes there itself;
// the others ask the app for the Help window.

// A scripted app. A command answers with the value given for it in `answers`
// and fails otherwise. Every call is kept in `window.calls` with its arguments.
const open = async (page: Page, url: string, answers: Record<string, unknown>) => {
  await page.addInitScript((answers) => {
    const calls: [string, unknown][] = [];
    Object.assign(window, {
      calls,
      __TAURI__: {
        core: {
          async invoke(command: string, args?: unknown) {
            calls.push([command, args]);
            if (command in answers) return answers[command];
            throw new Error(`The test has no answer for ${command}`);
          },
        },
        event: { listen: async () => () => {} },
      },
    });
  }, answers);
  await page.goto(url);
};

// What the page asked `open_help` for, one entry for each time it asked.
const helpAsked = (page: Page) =>
  page.evaluate(() =>
    (window as unknown as { calls: [string, unknown][] }).calls
      .filter(([command]) => command === "open_help")
      .map(([, args]) => args),
  );

const hub = "https://hub.example";

const idle = {
  mode: "Idle",
  reason: null,
  hive: null,
  relay: null,
  task: null,
  quota: null,
  setup: { consent: "Ok" },
};

// Each page of the app: the answers it needs to finish loading, a text that
// shows it has finished, and the help page and section its button opens.
const PAGES = [
  {
    name: "the status page",
    url: "/simple-view",
    answers: { get_state: idle },
    ready: { at: "#state-label", text: "Idle" },
    opens: { page: "getting-started", section: "after-you-start" },
    // The four entries of the sidebar: Status, Hives, Preferences and Help.
    before: 4,
  },
  {
    name: "the Welcome page",
    url: "/first-run",
    answers: {
      get_state: idle,
      run_setup_checks_cmd: {
        container_runtime: "Ok",
        hivectl: "Ok",
        github_signin: "Ok",
        claude_signin: "Ok",
        github_browser_signin: true,
        claude_browser_signin: true,
      },
    },
    ready: { at: "#continue-hint", text: "All checks passed. Click Continue to proceed." },
    opens: { page: "getting-started", section: "1-setup-checks" },
  },
  {
    name: "the Choose a hive page",
    url: "/choose-hive",
    answers: { get_state: idle, default_hub: hub, list_hub_hives: [], joined_hives: [] },
    ready: { at: "#status", text: "0 hives on this hub." },
    opens: { page: "getting-started", section: "2-choosing-a-hive" },
    // The four entries of the sidebar: Status, Hives, Preferences and Help.
    before: 4,
  },
  {
    name: "the consent page",
    url: "/consent",
    answers: {
      get_state: {
        ...idle,
        hive: { hub_url: hub, hive_name: "Alpha" },
        setup: { consent: { Missing: { fix: "Agree to the statement." } } },
      },
      consent_statement: {
        points: ["An AI agent will run commands on this computer."],
        confirmation: "I understand, and I agree.",
        tool: "claude",
      },
    },
    ready: { at: "#for-hive", text: "Read this before any task for Alpha runs." },
    opens: { page: "getting-started", section: "3-consent-what-forager-will-do" },
  },
  {
    name: "the Permissions window",
    url: "/permissions",
    answers: {},
    ready: { at: ".permission-name", text: "Host container runtime access" },
    opens: { page: "permissions", section: null },
  },
];

for (const { name, url, answers, ready, opens, before = 0 } of PAGES) {
  test(`Help with this page on ${name} opens the help for that page`, async ({ page }) => {
    await open(page, url, { ...answers, open_help: null });
    await expect(page.locator(ready.at).first()).toHaveText(ready.text);

    const help = page.getByRole("button", { name: "Help with this page", exact: true });
    await expect(help).toBeVisible();

    // The button has no accessibility violation in either colour scheme. In
    // the dark scheme the contrast rule is left out, as dark-contrast.spec.ts
    // leaves buttons out: the browser paints a button with its own dark face,
    // and axe reads the button's `background-color` instead.
    for (const colorScheme of ["light", "dark"] as const) {
      await page.emulateMedia({ colorScheme });
      const results = await new AxeBuilder({ page })
        .include("[data-help-page]")
        .disableRules(colorScheme === "dark" ? ["color-contrast"] : [])
        .analyze();
      expect(results.violations, `in the ${colorScheme} scheme`).toEqual([]);
    }

    // From the keyboard: Tab reaches the button first, after the sidebar when
    // the page has one, and Enter presses it.
    for (let i = 0; i < before; i++) await page.keyboard.press("Tab");
    await page.keyboard.press("Tab");
    await expect(help).toBeFocused();
    await page.keyboard.press("Enter");
    if (before > 0) {
      await expect(page).toHaveURL(new RegExp(`/help#${opens.section}$`));
      return;
    }
    await expect.poll(() => helpAsked(page)).toEqual([opens]);
  });
}
