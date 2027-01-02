import { expect, test } from "./scripted-service.ts";
import type { Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

// The accessibility gate over the app's own pages, ui/*.html. The gate was
// built on a hand-made prototype (ui/prototype/a11y-gate.html, scanned by
// a11y.spec.ts); this file runs what that gate runs — the full axe scan (in
// both colour schemes) and the keyboard checks (once; the scheme makes no
// difference to where the keyboard goes) — against every page a contributor
// actually sees (#806). What the scan asks of each page is what a
// screen reader such as Orca relies on: names, roles, landmarks and live
// regions; the keyboard test is the path a keyboard-only contributor takes
// through the page. That each dialog keeps the keyboard inside it, and the way
// in and out, is gated by the dialog's own spec, with dialog-keyboard.ts.

// The windows the app opens its pages in: the main window, the Permissions
// window, the Help window and the Session window.
const MAIN = { width: 800, height: 600 };
const PERMISSIONS = { width: 700, height: 600 };
const HELP = { width: 760, height: 640 };
const SESSION = { width: 1200, height: 720 };

const hub = "https://hub.example";

// A scripted app. A command answers with the value given for it in `answers`
// and fails otherwise.
const open = async (page: Page, url: string, answers: Record<string, unknown>) => {
  await page.addInitScript(
    ({ answers }) => {
      Object.assign(window, {
        foragerTest: {
          core: {
            async invoke(command: string) {
              if (command in answers) return answers[command];
              throw new Error(`The test has no answer for ${command}`);
            },
          },
          event: { listen: async () => () => {} },
        },
      });
    },
    { answers },
  );
  await page.goto(url);
};

// The violations axe finds on the page as it stands. Colour contrast is
// measured apart from the rest, as light-contrast.spec.ts and
// dark-contrast.spec.ts measure it, for the reason they leave buttons out:
// the browser paints a button with its own face, and axe reads the button's
// `background-color` instead, which is not that face. Leaving the rule out of
// the full scan keeps every other rule on every control.
const violations = async (page: Page) => {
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
  const all = await new AxeBuilder({ page }).disableRules(["color-contrast"]).analyze();
  // No rule gives the page itself a background, so the browser paints its own
  // (`Canvas`, white in the light scheme, dark in the dark scheme). Naming
  // that colour paints nothing new and makes axe measure against the colour
  // that is painted.
  await page.addStyleTag({ content: ":root { background-color: Canvas; }" });
  const contrast = await new AxeBuilder({ page })
    .withRules(["color-contrast"])
    .exclude("button")
    .analyze();
  return [...all.violations, ...contrast.violations];
};

// What the keyboard can reach, in the order Tab reaches it: the name of every
// control that is on the page, enabled, and in the tab order.
const controls = (page: Page) =>
  page.evaluate(() => {
    const name = (el: Element) =>
      el.id !== "" ? `#${el.id}` : `${el.tagName.toLowerCase()}: ${(el.textContent ?? "").trim()}`;
    return [
      ...document.querySelectorAll<HTMLElement>(
        "a, button, input, select, textarea, summary, [tabindex]",
      ),
    ]
      .filter((el) => el.tabIndex >= 0 && !el.disabled && el.getClientRects().length > 0)
      .map(name);
  });

// The name of the control the keyboard is on.
const focused = (page: Page) =>
  page.evaluate(() => {
    const el = document.activeElement;
    if (el === null || el === document.body) return "nothing";
    return el.id !== ""
      ? `#${el.id}`
      : `${el.tagName.toLowerCase()}: ${(el.textContent ?? "").trim()}`;
  });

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
      fix: "Install hivectl. Then press Recheck setup.",
    },
  },
  github_signin: "Ok",
  claude_signin: "Ok",
  github_browser_signin: true,
  claude_browser_signin: true,
};

// What the Status page works on, as status-page.spec.ts has it.
const working = {
  mode: "Working",
  reason: null,
  hive: { hub_url: hub, hive_name: "example-hive" },
  relay: {
    hive_name: "example-hive",
    status: "working",
    isolation: "podman",
    version: "6.0.0",
  },
  task: {
    repository: "example-org/example-repo",
    issue_or_pr: "#123",
    elapsed_seconds: 1080,
    progress: "Running the tests",
  },
  quota: {
    tool: "Claude Code",
    percent_remaining: 62,
    reserve_percent: 20,
    window_reset_seconds: null,
  },
};

// The finished tasks the hive lists, as activity-app.ts has them.
const task = (more: object = {}) => ({
  ended_at: "2026-12-24T14:05:00Z",
  repository: "example-org/garden-app",
  number: 482,
  result: "finished",
  rework: false,
  pushed: null,
  opened_pull_request: false,
  pull_requests: [],
  why: null,
  seconds: 1381,
  model: "claude-opus-5-5",
  effort: "high",
  ...more,
});
const tasks = [
  task({
    opened_pull_request: true,
    pull_requests: [{ repository: "example-org/garden-app", number: 491 }],
  }),
  task({
    repository: "example-org/docs",
    number: 118,
    result: "handed_back",
    why: "the relay lost its connection",
  }),
];
const activity = { state: "tasks", hive: "example-hive", tasks, more: false };

// The relays the "Your relays" page lists, as relays.spec.ts has them.
const relaysState = {
  mode: "Idle",
  reason: null,
  relay: null,
  hive: { hub_url: hub, hive_name: "bees" },
  relay_model: { model: "claude-opus-5-5", effort: "medium" },
  relays: [
    {
      name: "bees",
      mode: "Working",
      relay: { hive_name: "bees", status: "working", isolation: "podman", version: "6.0.0" },
      task: { repository: "owner/repo", issue_or_pr: "#7" },
      reason: null,
      quota: null,
    },
    {
      name: "docs",
      mode: "Idle",
      relay: { hive_name: "bees", status: "stopped", isolation: "podman", version: "6.0.0" },
      task: null,
      reason: { NoWork: { action: "Wait for work to become available" } },
      quota: null,
    },
  ],
  relay_roles: { docs: "reviewer" },
};

// The settings of one named relay, as relay-settings.spec.ts has them.
const settingsState = {
  mode: "Idle",
  reason: { NoWork: { action: "Wait for work to become available" } },
  hive: { hub_url: hub, hive_name: "bees" },
  relay: { hive_name: "bees", status: "stopped", isolation: "podman", version: "6.0.0" },
  task: null,
  quota: null,
  tool: "claude",
  setup: { consent: "Ok" },
  after_task: null,
  starting: null,
  relays: [
    {
      name: "bees",
      mode: "Idle",
      relay: { hive_name: "bees", status: "stopped", isolation: "podman", version: "6.0.0" },
      task: null,
      reason: { NoWork: { action: "Wait for work to become available" } },
      quota: null,
    },
    {
      name: "docs",
      mode: "Idle",
      relay: { hive_name: "bees", status: "stopped", isolation: "podman", version: "6.0.0" },
      task: null,
      reason: { NoWork: { action: "Wait for work to become available" } },
      quota: null,
    },
  ],
  relay_role: null,
  relay_roles: { docs: "reviewer" },
  relay_model: { model: "claude-opus-5-5", effort: "high" },
  hive_model: { model: "", effort: "" },
  default_model: { model: "claude-opus-5-5", effort: "high" },
  default_limits: {},
  hive_limits: {},
  relay_limits: { docs: { memory_gb: 7 } },
  started_limits: { bees: {}, docs: { memory_gb: 7 } },
};

// The Preferences page's state, as preferences.spec.ts has it.
const preferencesState = {
  mode: "Idle",
  reason: null,
  relay: null,
  task: null,
  hive: { hub_url: "https://alpha.example", hive_name: "alpha" },
  quota_reserve_percent: 30,
  default_model: { model: "claude-opus-5-5", effort: "high" },
  relay_role: "reviewer",
};

// The session of a relay, as session.spec.ts has it, with a coloured word so
// the scan covers the colours of the terminal screen.
const screen = (lines: string[]) => ({
  columns: 200,
  rows: 50,
  cursor: [2, 1],
  lines: [...lines, ...Array<string>(50 - lines.length).fill("")],
});
const session = {
  relay: "Bees",
  isolation: "docker",
  state: "live",
  snapshot: screen(["\x1b[31mReading\x1b[39m the issue", "> "]),
};

// What the Help page asks the app on opening, as its own spec has it
// (help-page.spec.ts). The Help window's pages carry no script, so they ask
// nothing.
const helpState = {
  ...idle,
  hive: { hub_url: "https://alpha.example", hive_name: "alpha" },
};

// Every page of the app: the answers it needs to finish loading, what shows
// it has finished, and anything to open first. To put a new page under the
// gate, add its entry at the end of this list; nothing else changes.
interface Place {
  name: string;
  url: string;
  answers: Record<string, unknown>;
  size?: { width: number; height: number };
  // What to open or press before the scan, and whether the keyboard test
  // applies: a modal dialog keeps the keyboard inside it, which stop.spec.ts
  // gates on the Status page.
  prepare?: (page: Page) => Promise<void>;
  keyboard?: boolean;
  ready: (page: Page) => Promise<void>;
}

// The Status page on its own, which the standalone tests at the foot of this
// file open as well: looking it up by its name in PAGES would break them the
// moment that name is reworded.
const statusPage: Place = {
  name: "the Status page",
  url: "/simple-view",
  answers: { get_state: working, finished_tasks: activity, open_help: null },
  ready: async (page) => {
    await expect(page.locator("#state-label")).toHaveText("Working");
    await expect(page.locator("#btn-stop")).toBeEnabled();
    // The recent work is asked for by itself, and adds links when it lands.
    await expect(page.locator("#recent-work")).toContainText("#482");
  },
};

// The help articles, which scripts/build-help.mjs builds from docs/ into two
// pages each: the Help page of the app window, and the page of the same
// document in the Help window, whose links name the files that window shows.
// A contributor reads the articles like any other page, so the gate walks
// them too; help-page.spec.ts checks the design of the Help windows apart
// from this gate.
const HELP_ARTICLES = [
  { file: "help", topic: "getting-started", title: "Getting started: what Forager asks of you" },
  { file: "help-troubleshooting", topic: "troubleshooting", title: "Troubleshooting" },
  { file: "help-permissions", topic: "permissions", title: "Forager Permissions" },
  { file: "help-what-you-agreed-to", topic: "what-you-agreed-to", title: "What you agreed to" },
];

const helpArticles = (): Place[] =>
  HELP_ARTICLES.flatMap(({ file, topic, title }) => [
    {
      name: `the Help page's ${title} article`,
      url: `/${file}`,
      answers: { get_state: helpState, open_help: null },
      ready: async (page: Page) => {
        await expect(page.getByRole("navigation", { name: "Help topics" })).toBeVisible();
        await expect(page.locator("#sidebar-state")).not.toHaveText("Connecting…");
        await expect(page.locator(`article[data-topic="${topic}"] h2`).first()).toHaveText(title);
      },
    },
    {
      name: `the Help window's ${title} article`,
      url: `/help/${topic}`,
      answers: {},
      size: HELP,
      ready: async (page: Page) => {
        await expect(page.getByRole("heading", { level: 1 })).toHaveText("Help");
        await expect(page.locator(`article[data-topic="${topic}"] h2`).first()).toHaveText(title);
      },
    },
  ]);

const PAGES: Place[] = [
  {
    name: "the Welcome page",
    url: "/first-run",
    answers: { get_state: idle, run_setup_checks_cmd: setupChecks },
    ready: async (page) => {
      await expect(page.locator("#continue-hint")).toHaveText("One step left: hivectl.");
      await expect(page.locator("#check-hivectl .check-status")).toHaveText("Do this now");
    },
  },
  {
    name: "the consent page",
    url: "/consent?from=welcome",
    answers: {
      get_state: {
        ...idle,
        hive: { hub_url: hub, hive_name: "Alpha" },
        setup: { consent: { Missing: { fix: "Agree to the statement." } } },
      },
      consent_statement: {
        points: ["An AI agent will run commands on this computer."],
        confirmation: "I understand, and I agree.",
        statement: 1,
      },
    },
    ready: async (page) => {
      await expect(
        page.getByRole("checkbox", { name: "I understand, and I agree." }),
      ).toBeVisible();
    },
  },
  {
    name: "the Permissions page",
    url: "/permissions",
    answers: {},
    size: PERMISSIONS,
    prepare: async (page) => {
      await page.evaluate(() => {
        for (const details of document.querySelectorAll("details")) details.open = true;
      });
    },
    ready: async (page) => {
      await expect(page.locator(".permission-details li").first()).toBeVisible();
    },
  },
  {
    name: "the Choose a hive page",
    url: "/choose-hive",
    answers: {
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
      check_hive_rules: {
        can_start: true,
        why: null,
        accepted_models: ["claude-opus-5-5", "claude-sonnet-5-5"],
        min_effort: "medium",
      },
      offered_models: { models: ["claude-opus-5-5", "claude-sonnet-5-5"], all_answered: true },
    },
    ready: async (page) => {
      await expect(page.getByRole("heading", { name: "Beta" })).toBeVisible();
      await expect(page.locator("#start-why")).toHaveText(
        "Read and agree to the statement about what Forager will do first.",
      );
      // The hive's answer about what it accepts is the last thing to land.
      await expect(page.locator("#rules")).toContainText("This hive accepts:");
    },
  },
  statusPage,
  {
    name: "the Status page with its stop dialog open",
    url: "/simple-view",
    answers: { get_state: working, finished_tasks: activity, open_help: null },
    // The open dialog is what the keyboard sees; stop.spec.ts gates the way
    // in and out of it, so the tab-order test does not apply here.
    keyboard: false,
    prepare: async (page) => {
      await page.getByRole("button", { name: "Stop contributing" }).click();
    },
    ready: async (page) => {
      await expect(page.getByRole("dialog", { name: "Stop contributing?" })).toBeVisible();
      await expect(page.locator("#stop-cancel")).toBeFocused();
      await expect(page.locator("#recent-work")).toContainText("#482");
    },
  },
  {
    name: "the Activity page",
    url: "/activity",
    answers: {
      get_state: {
        ...working,
        relay_model: null,
        relays: [],
        relay_roles: {},
      },
      finished_tasks: activity,
    },
    ready: async (page) => {
      await expect(page.locator("#subtitle")).toHaveText(
        "Your finished work on example-hive, newest first.",
      );
    },
  },
  {
    name: "the Your relays page",
    url: "/relays",
    answers: {
      get_state: relaysState,
      joined_hives: [
        { name: "bees", hub: "", active: true, disabled: false, relays: ["docs", "scan"] },
      ],
      offered_models: { models: ["claude-opus-5-5", "claude-sonnet-5-5"], all_answered: true },
      check_hive_rules: {
        can_start: true,
        why: null,
        accepted_models: ["claude-opus-5-5", "claude-sonnet-5-5"],
        min_effort: null,
      },
    },
    ready: async (page) => {
      await expect(page.getByRole("heading", { name: "bees", exact: true })).toBeVisible();
      await expect(page.getByRole("heading", { name: "docs", exact: true })).toBeVisible();
      // The form's model list is the last thing the hive answers for.
      await expect(page.locator("#rules")).toContainText("This hive accepts:");
    },
  },
  {
    name: "the Relay settings page",
    url: "/relay-settings#docs",
    answers: {
      get_state: settingsState,
      joined_hives: [
        {
          name: "bees",
          active: true,
          relays: ["docs", "scan"],
          relay_tools: { docs: "claude", scan: "claude" },
          relay_models: { docs: { model: "claude-sonnet-5-5", effort: "low" } },
        },
      ],
      computer: { memory_gb: 32, free_memory_gb: 24, cpus: 8 },
      offered_models: { models: ["claude-opus-5-5", "claude-sonnet-5-5"], all_answered: true },
      check_hive_rules: {
        can_start: true,
        why: null,
        accepted_models: [],
        accepted_models_are_patterns: false,
        min_effort: "medium",
        any_model: true,
      },
    },
    // The memory and CPU limits sit in a disclosure the page keeps closed
    // unless the copies do not fit; open it, as the Permissions page and the
    // Session window do, so the scan and the keyboard cover them.
    prepare: async (page) => {
      await page.evaluate(() => {
        for (const details of document.querySelectorAll("details")) details.open = true;
      });
    },
    ready: async (page) => {
      await expect(page.getByRole("heading", { level: 1 })).toHaveText("Settings for docs");
      // The model list is the last thing the hive answers for.
      await expect(page.getByLabel("Model", { exact: true })).toHaveValue("claude-sonnet-5-5");
    },
  },
  {
    name: "the Preferences page",
    url: "/preferences",
    answers: {
      get_state: preferencesState,
      joined_hives: [
        { name: "alpha", hub: "https://alpha.example", active: true, disabled: false },
      ],
      run_setup_checks_cmd: {
        container_runtime: "Ok",
        hivectl: "Ok",
        github_signin: "Ok",
        claude_signin: "Ok",
      },
      "plugin:app|version": "1.2.3",
      build_commit: null,
      tool_models: ["claude-opus-5-5", "claude-sonnet-5-5"],
      open_permissions: null,
      open_help: null,
    },
    ready: async (page) => {
      await expect(page.getByRole("heading", { name: "Contributing" })).toBeVisible();
    },
  },
  {
    name: "the Feedback page",
    url: "/feedback",
    answers: {
      get_state: {
        mode: "Idle",
        reason: null,
        relay: null,
        task: null,
        hive: { hub_url: "https://alpha.example", hive_name: "alpha" },
      },
      kept_feedback: { page: null, outcome: null },
      feedback_account: { state: "signed_in", login: "example-user" },
    },
    ready: async (page) => {
      await expect(page.getByRole("group", { name: "Kind" })).toBeVisible();
      await expect(page.locator("#sidebar-state")).not.toHaveText("Connecting…");
    },
  },
  {
    name: "the Session window",
    url: "/session",
    answers: { session_view: session },
    size: SESSION,
    prepare: async (page) => {
      await page.evaluate(() => {
        for (const details of document.querySelectorAll("details")) details.open = true;
      });
    },
    ready: async (page) => {
      await expect(page.getByRole("heading", { name: "Bees" })).toBeVisible();
    },
  },
  {
    name: "the page a browser tab gets when Forager is not running",
    url: "/",
    answers: {},
    ready: async (page) => {
      await expect(page.getByRole("heading", { name: "Forager" })).toBeVisible();
    },
  },
  ...helpArticles(),
];

// Open one of the places above: what it shows when it has finished loading,
// and anything to open or press first.
const visit = async (page: Page, place: Place) => {
  await page.setViewportSize(place.size ?? MAIN);
  await open(page, place.url, place.answers);
  if (place.prepare) await place.prepare(page);
  await place.ready(page);
};

for (const scheme of ["light", "dark"] as const) {
  test.describe(`the ${scheme} scheme`, () => {
    test.use({ colorScheme: scheme });

    for (const place of PAGES) {
      test(`${place.name} has no accessibility violations`, async ({ page }) => {
        await visit(page, place);
        expect(await violations(page), place.name).toEqual([]);
      });
    }
  });
}

test.describe("the keyboard", () => {
  // The scheme makes no difference to where the keyboard goes.
  test.use({ colorScheme: "light" });

  for (const place of PAGES) {
    if (place.keyboard === false) continue;
    test(`the keyboard reaches every control on ${place.name}, in order`, async ({ page }) => {
      await visit(page, place);
      const order = await controls(page);
      // Start from nothing, so the first Tab is the first control.
      await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
      for (const control of order) {
        await page.keyboard.press("Tab");
        expect(await focused(page), `${control} on ${place.name}`).toBe(control);
      }
    });
  }
});

test("the gate fails on an unlabelled control on a real page", async ({ page }) => {
  await visit(page, statusPage);
  // Inject an unlabelled button (no accessible name) to prove the gate over
  // the real pages catches what the prototype gate catches (a11y.spec.ts).
  await page.evaluate(() => {
    const btn = document.createElement("button");
    btn.id = "unlabelled-btn";
    document.querySelector("main")?.appendChild(btn);
  });

  const results = await new AxeBuilder({ page }).disableRules(["color-contrast"]).analyze();
  const unlabelled = results.violations.filter((v) => v.id === "button-name");
  expect(unlabelled.length).toBeGreaterThan(0);
});

test("the Status page announces its changes to a screen reader", async ({ page }) => {
  await visit(page, statusPage);
  // The words the page says are in a live region, and what went wrong is an
  // alert: what Orca reads out as the page changes.
  const announce = page.locator("#announce");
  await expect(announce).toHaveAttribute("role", "status");
  await expect(announce).toHaveAttribute("aria-live", "polite");
  await expect(page.locator("#connection-error")).toHaveAttribute("role", "alert");
  await expect(page.locator("#saved")).toHaveAttribute("aria-live", "polite");
});
