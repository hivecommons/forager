import { expect, test } from "./scripted-service.ts";
import type { Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

// The Status page while more than one relay runs: a list of all of them, and a
// page for each, led to from the list and from the sidebar.

const relay = { status: "working", isolation: "podman", version: "6.0.0" };
const task = (issue: string, minutes: number) => ({
  repository: "example-org/garden-app",
  issue_or_pr: issue,
  elapsed_seconds: minutes * 60,
  progress: null,
});
const noWork = { NoWork: { action: "Wait for work to become available" } };
const quota = {
  tool: "Claude Code",
  percent_remaining: 62,
  reserve_percent: 20,
  window_reset_seconds: null,
};
const row = (name: string, more: object = {}) => ({
  name,
  mode: "Working",
  relay,
  task: null,
  reason: null,
  quota: null,
  ...more,
});
const scan = row("docs-scan", { task: task("#121", 4) });
const review = row("docs-review", { mode: "Idle", reason: noWork, role: "reviewer" });
const own = row("bees", { task: task("#495", 18), quota });
const state = {
  mode: "Working",
  reason: null,
  hive: { hub_url: "https://hub.example", hive_name: "bees" },
  relay,
  task: task("#495", 18),
  quota,
  tool: "claude",
  relay_model: { model: "claude-opus-5-5", effort: "high" },
  setup: { consent: "Ok" },
  after_task: null as string | null,
  starting: null,
  relays: [own, scan, review],
  relay_roles: { "docs-review": "reviewer" },
};
type State = typeof state;

type Scripted = { calls: [string, unknown][]; push(state: unknown): void; drop(): void };

const open = async (
  page: Page,
  first: object = state,
  url = "/simple-view",
  profile: object = {},
) => {
  await page.addInitScript(
    ({ first, profile }) => {
      let current: unknown = first;
      const calls: [string, unknown][] = [];
      const handlers = new Map<string, (event: { payload: unknown }) => void>();
      Object.assign(window, {
        calls,
        push(next: unknown) {
          current = next;
          handlers.get("forager://state")?.({ payload: next });
        },
        drop: () => handlers.get("forager://disconnected")?.({ payload: null }),
        foragerTest: {
          core: {
            async invoke(command: string, args?: unknown) {
              if (command === "joined_hives")
                return [
                  {
                    name: "bees",
                    active: true,
                    relay_tools: { "docs-scan": "claude", "docs-review": "codex" },
                    ...profile,
                  },
                ];
              if (command === "finished_tasks") throw "Not running";
              if (command !== "get_state") calls.push([command, args ?? null]);
              return current;
            },
          },
          event: {
            async listen(event: string, handler: (event: { payload: unknown }) => void) {
              handlers.set(event, handler);
              return () => {};
            },
          },
        },
      });
    },
    { first, profile },
  );
  await page.goto(url);
};
const push = (page: Page, next: object) =>
  page.evaluate((next) => (window as unknown as Scripted).push(next), next);
const calls = (page: Page) => page.evaluate(() => (window as unknown as Scripted).calls);
const title = (page: Page) => page.getByRole("heading", { level: 1 });
const item = (page: Page, name: string) => page.locator(`#relay-rows li[data-relay="${name}"]`);
const menu = (page: Page) => page.locator(".nav-relays");
const foot = (page: Page) => page.locator("#sidebar-status");

test("the cards list each relay with its task, and the sidebar has them", async ({ page }) => {
  await open(page);
  await expect(title(page)).toHaveText("Status");
  const list = page.locator("#all-relays");
  await expect(list.getByRole("heading", { level: 3 })).toHaveText([
    "bees",
    "docs-scan",
    "docs-review",
  ]);
  // The card at the top counts them, and names the hive they work for.
  await expect(page.locator("#all-summary-title")).toHaveText("2 of 3 relays are working");
  await expect(page.locator("#all-summary-working")).toHaveText("They work for bees.");
  await expect(item(page, "bees")).toContainText("The hive's own relay");
  await expect(item(page, "docs-scan")).toContainText("A relay you added");
  await expect(item(page, "bees")).toContainText("example-org/garden-app #495");
  await expect(item(page, "bees")).toContainText("Running for 18 min");
  await expect(item(page, "docs-review")).toContainText("No work available from the hive.");
  await expect(item(page, "docs-review").locator(".relay-card-facts")).toContainText("reviewer");
  await expect(page.locator("#usage-note")).toHaveText(
    "The relays with this AI tool share it. Each stops taking tasks when 20% is left.",
  );
  await expect(page.locator("#state")).toBeHidden();
  // The row of a stop of one relay is gone; the one stop is on the summary
  // card, and the link beside the cards leads to Your relays.
  await expect(page.locator("#stop-row")).toBeHidden();
  await expect(page.getByRole("button", { name: "Stop all" })).toBeVisible();
  await expect(page.getByRole("link", { name: "Add or remove a relay" })).toHaveAttribute(
    "href",
    "relays.html",
  );
  await expect(menu(page).getByRole("link")).toHaveText([
    "All relays",
    "bees",
    "docs-scan",
    "docs-review",
  ]);
  await expect(menu(page).locator('[aria-current="page"]')).toHaveText(["All relays"]);
  // The first card stands right under the title: 0.75rem, as on the other pages.
  const [header, usage] = await Promise.all(
    [".page-header", "#usage"].map((box) => page.locator(box).boundingBox()),
  );
  expect(usage!.y - header!.y - header!.height).toBe(12);
  await expect(foot(page)).toHaveText(/^\s*2 of 3 working\s*bees\s*$/);
});

test("the hive's own card says why it does nothing, as an added relay's does", async ({ page }) => {
  // The banner that would say it is hidden while the hive has an added relay,
  // so the reason is on the card, in the same words as an added relay's.
  const reserve = { QuotaReserveReached: { action: "" } };
  const waiting = {
    ...state,
    mode: "Idle",
    task: null,
    reason: reserve,
    relays: [
      { ...own, mode: "Idle", task: null, reason: reserve },
      { ...own, name: "docs-scan", mode: "Idle", task: null, reason: reserve },
    ],
  };
  await open(page, waiting, "/simple-view", { relays: ["docs-scan"] });
  await expect(page.locator("#state")).toBeHidden();
  await expect(item(page, "bees").locator(".relay-card-why")).toHaveText(
    "Quota reserve reached; waiting for reset.",
  );
  await expect(item(page, "docs-scan").locator(".relay-card-why")).toHaveText(
    "Quota reserve reached; waiting for reset.",
  );

  // It ended by itself: the card says why it needs attention, also once its
  // container is gone. A stop the person asked for says nothing.
  const ended = {
    ...state,
    mode: "NeedsAttention",
    task: null,
    reason: { ModelUsageUnreadable: { action: "" } },
    relay: { ...relay, status: "stopped" },
    relays: [scan],
  };
  await push(page, ended);
  await expect(item(page, "bees").locator(".relay-card-state")).toHaveText("Needs attention");
  await expect(item(page, "bees").locator(".relay-card-why")).toHaveText(
    "Forager cannot read how much of this model's usage is left, so the relay takes no tasks.",
  );
  await push(page, { ...ended, mode: "Idle", reason: noWork });
  await expect(item(page, "bees").locator(".relay-card-state")).toHaveText("Not running");
  await expect(item(page, "bees").locator(".relay-card-why")).toHaveCount(0);
});

test("Stop on the hive's own relay leaves another relay's start alone", async ({ page }) => {
  // Only the hive's own relay runs; an added one is still starting, so it has
  // no row yet. Stop of the own relay names it, and stops only it.
  const starts = {
    ...state,
    relays: [own],
    starting: { relay: "docs-review", downloading: false, since: 1 },
  };
  await open(page, starts, "/simple-view", { relays: ["docs-review"] });
  await expect(item(page, "docs-review").locator(".relay-card-state")).toHaveText("Starting…");
  await item(page, "bees").getByRole("button", { name: "Stop: bees" }).click();
  const dialog = page.getByRole("dialog", { name: "Stop bees?" });
  await expect(dialog).toContainText("The other relays keep going.");
  await dialog.getByRole("button", { name: "Hand the task back and stop now" }).click();
  expect(await calls(page)).toEqual([["quit", { finishFirst: false, relay: "bees" }]]);
});

test("with one relay the page is as before", async ({ page }) => {
  await open(page, { ...state, relays: [own] });
  await expect(title(page)).toHaveText("Status");
  await expect(page.locator("#state-label")).toHaveText("Working");
  await expect(menu(page)).toHaveCount(0);
  await expect(page.locator("#all-relays")).toBeHidden();
  await expect(page.getByRole("button", { name: "Stop contributing" })).toBeVisible();
});

test("a card with a task says why its relay needs attention", async ({ page }) => {
  const reason = { RelayStopFailed: { action: "Choose Stop to try again" } };
  const why = "The relay could not be stopped; it may still take work. Choose Stop to try again.";
  const stuck = { ...scan, mode: "NeedsAttention", reason };
  await open(page, { ...state, relays: [own, stuck, review] });
  await expect(item(page, "docs-scan").locator(".relay-card-task")).toContainText(
    "example-org/garden-app #121",
  );
  await expect(item(page, "docs-scan")).toContainText("Running for 4 min");
  await expect(item(page, "docs-scan").locator(".relay-card-why")).toHaveText(why);
  // The same words as on the relay's own page. The other cards have no such line.
  await expect(item(page, "bees").locator(".relay-card-why")).toHaveCount(0);
  await item(page, "docs-scan").getByRole("link", { name: "docs-scan", exact: true }).click();
  await expect(page.locator("#why")).toHaveText(why);
});

test("a row pauses, resumes and stops its own relay", async ({ page }) => {
  await open(page);
  await item(page, "docs-scan").getByRole("button", { name: "Pause: docs-scan" }).focus();
  await page.keyboard.press("Enter");
  const paused = { ...scan, mode: "Paused", reason: { Paused: { action: "" } } };
  await push(page, { ...state, relays: [own, paused, review] });
  const resume = item(page, "docs-scan").getByRole("button", { name: "Resume: docs-scan" });
  await expect(resume).toBeFocused();
  await resume.click();
  await item(page, "docs-scan").getByRole("button", { name: "Stop: docs-scan" }).click();
  const dialog = page.getByRole("dialog", { name: "Stop docs-scan?" });
  await expect(dialog).toContainText("The other relays keep going.");
  await dialog.getByRole("button", { name: "Finish the current task, then stop" }).click();
  expect(await calls(page)).toEqual([
    ["pause", { relay: "docs-scan" }],
    ["resume", { relay: "docs-scan" }],
    ["quit", { finishFirst: true, relay: "docs-scan" }],
  ]);
});

test("Stop all stops every relay, and can be taken back", async ({ page }) => {
  await open(page);
  await page.getByRole("button", { name: "Stop all" }).click();
  const dialog = page.getByRole("dialog", { name: "Stop all relays?" });
  await dialog.getByRole("button", { name: "Finish the current tasks, then stop" }).click();
  const draining = { mode: "Draining", after_task: "Stop" };
  await push(page, {
    ...state,
    ...draining,
    relays: [
      { ...own, ...draining },
      { ...scan, ...draining },
    ],
  });
  await expect(page.locator(".btn-primary:visible")).toHaveText(["Keep contributing"]);
  await page.getByRole("button", { name: "Keep contributing" }).click();
  expect(await calls(page)).toEqual([
    ["quit", { finishFirst: true }],
    ["keep_contributing", null],
  ]);
});

test("a relay has its own page, with controls for it alone", async ({ page }) => {
  await open(page);
  await item(page, "docs-review").getByRole("link", { name: "docs-review", exact: true }).click();
  await expect(title(page)).toHaveText("docs-review");
  await expect(title(page)).toBeFocused();
  await expect(menu(page).locator('[aria-current="page"]')).toHaveText(["docs-review"]);
  await expect(page.locator("#state-label")).toHaveText("Idle");
  await expect(page.locator("#tool-card")).toContainText("Codex");
  for (const id of ["all-relays", "usage", "recent-section"])
    await expect(page.locator(`#${id}`)).toBeHidden();

  await page.getByRole("button", { name: "Pause", exact: true }).click();
  await page.getByRole("switch", { name: "No new tasks" }).click();
  await page.getByRole("button", { name: "Stop", exact: true }).click();
  await page
    .getByRole("dialog", { name: "Stop docs-review?" })
    .getByRole("button", { name: "Stop", exact: true })
    .click();
  expect(await calls(page)).toEqual([
    ["pause", { relay: "docs-review" }],
    ["set_no_new_tasks", { enabled: true, relay: "docs-review" }],
    ["quit", { finishFirst: false, relay: "docs-review" }],
  ]);
});

test("the service gets no name for the hive's own relay, but for a stop", async ({ page }) => {
  await open(page);
  await item(page, "bees").getByRole("button", { name: "Pause: bees" }).click();
  await menu(page).getByRole("link", { name: "bees" }).click();
  await page.getByRole("button", { name: "Pause", exact: true }).click();
  await page.getByRole("switch", { name: "No new tasks" }).click();
  await page.getByRole("button", { name: "Stop", exact: true }).click();
  await page.getByRole("button", { name: "Hand the task back and stop now" }).click();
  // Without its name a stop would be for every relay.
  expect(await calls(page)).toEqual([
    ["pause", {}],
    ["pause", {}],
    ["set_no_new_tasks", { enabled: true }],
    ["quit", { finishFirst: false, relay: "bees" }],
  ]);
});

test("a saved relay brings up the overview even when hivectl capitalizes the hive name", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  const idle = { ...state, mode: "Idle", relay: null, task: null, relays: [] };
  await open(page, idle, "/simple-view", {
    name: "Bees",
    relays: ["docs-scan"],
    own_tools: ["omp"],
  });

  const own = item(page, "bees");
  const scan = item(page, "docs-scan");
  // The card names the tool the relay will really run, and says where
  // hivectl has another one saved.
  await expect(own).toContainText("Claude Code");
  await expect(own).toContainText("claude-opus-5-5 · effort high");
  await expect(own).toContainText(
    "Oh My Pi is saved for this hive in hivectl, so its own relay cannot run Claude Code.",
  );
  await expect(scan).toBeVisible();

  const first = (await own.boundingBox())!;
  const second = (await scan.boundingBox())!;
  const grid = (await page.locator("#relay-rows").boundingBox())!;
  expect(first.y).toBe(second.y);
  expect(second.x + second.width).toBeCloseTo(grid.x + grid.width, 0);

  await page.evaluate(() => {
    const core = window.foragerTest.core;
    const invoke = core.invoke;
    core.invoke = (command, args) =>
      command === "start_contributing" ? new Promise(() => {}) : invoke(command, args);
  });
  await scan.getByRole("button", { name: "Start: docs-scan" }).click();
  await expect(scan.locator(".relay-card-state")).toHaveText("Starting…");
  await expect(page.locator("#all-summary-title")).toHaveText("1 of 2 relays is working");
  await expect(page.locator("#all-summary-title")).toHaveClass(/relays-working/);
});

test("while no relay runs, the card at the top says how to start one", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  const idle = { ...state, mode: "Idle", relay: null, task: null, relays: [] };
  await open(page, idle, "/simple-view", { relays: ["docs-scan"] });

  await expect(item(page, "docs-scan")).toBeVisible();
  await expect(page.locator("#all-summary-title")).toHaveText("No relay is running");
  await expect(page.locator("#all-summary-title")).toHaveClass(/relays-working/);
  await expect(page.locator("#all-summary-working")).toHaveText(
    "Start a relay below to work for bees.",
  );
  await expect(page.locator("#btn-stop-all")).toBeHidden();
  expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);

  // One that runs and waits for a task: the card counts again, with Stop all.
  await page.evaluate((next) => (window as unknown as Scripted).push(next), {
    ...idle,
    relays: [row("docs-scan", { mode: "Idle", reason: noWork })],
  });
  await expect(page.locator("#all-summary-title")).toHaveText("0 of 2 relays are working");
  await expect(page.locator("#all-summary-working")).toHaveText("None of them works for bees.");
  await expect(page.locator("#btn-stop-all")).toBeVisible();
});

test("a relay's name is a link only while it has a page of its own (#947)", async ({ page }) => {
  const idle = { ...state, mode: "Idle", relay: null, task: null, relays: [] };
  await open(page, idle, "/simple-view", { relays: ["docs-scan", "docs-review"] });

  // Saved and not running: there is no page to open, so the name is text.
  await expect(item(page, "docs-scan")).toBeVisible();
  for (const name of ["bees", "docs-scan", "docs-review"]) {
    await expect(item(page, name).locator(".relay-card-name")).toHaveText(name);
    await expect(item(page, name).locator(".relay-card-name a")).toHaveCount(0);
  }

  // Once one runs, its name leads to its page again, and the others' to theirs.
  await push(page, { ...idle, relays: [row("docs-scan", { mode: "Idle", reason: noWork })] });
  // Only the name: the card's "Settings: docs-scan" is a link too.
  const link = item(page, "docs-scan")
    .locator(".relay-card-name")
    .getByRole("link", { name: "docs-scan" });
  await expect(link).toBeVisible();
  await expect(item(page, "docs-review").locator(".relay-card-name a")).toHaveCount(0);
  await link.click();
  await expect(title(page)).toHaveText("docs-scan");
});

test("Start on a card leads to the consent first, and starts nothing (#947)", async ({ page }) => {
  const idle = {
    ...state,
    mode: "Idle",
    relay: null,
    task: null,
    relays: [],
    setup: { consent: { Missing: { fix: "Review and confirm the consent statement" } } },
  };
  await open(page, idle, "/simple-view", { relays: ["docs-scan"] });

  // Keep what the page with the card sends where it outlives the page.
  await page.evaluate(() => {
    const core = (window as unknown as { foragerTest: { core: { invoke: Function } } }).foragerTest
      .core;
    const invoke = core.invoke;
    core.invoke = (command: string, args?: unknown) => {
      const sent = JSON.parse(sessionStorage.getItem("sent") ?? "[]");
      sessionStorage.setItem("sent", JSON.stringify([...sent, command]));
      return invoke(command, args);
    };
  });
  await item(page, "docs-scan").getByRole("button", { name: "Start" }).click();
  await page.waitForURL(/\/consent/);
  await expect(page.getByText("Consent required before starting work")).toHaveCount(0);
  // The page that had the card sent no start before it went, and the consent
  // page, which asks for its statement, sends none either.
  const sent: string[] = await page.evaluate(() =>
    JSON.parse(sessionStorage.getItem("sent") ?? "[]"),
  );
  const starts = (commands: string[]) => commands.filter((command) => command.startsWith("start"));
  expect(starts(sent)).toEqual([]);
  expect(starts((await calls(page)).map(([command]) => command))).toEqual([]);
});

test("the overview switch works with only added relays running", async ({ page }) => {
  await open(page, {
    ...state,
    mode: "Idle",
    relay: null,
    task: null,
    relays: [scan, review, row("paused", { mode: "Paused" })],
  });
  const toggle = page.getByRole("switch", { name: "No new tasks" });
  await expect(toggle).toBeEnabled();
  await expect(toggle).toHaveAccessibleDescription(
    "Every relay finishes its task, then takes no more.",
  );
  await toggle.click();
  await expect
    .poll(() => calls(page))
    .toEqual([
      ["set_no_new_tasks", { enabled: true, relay: "docs-scan" }],
      ["set_no_new_tasks", { enabled: true, relay: "docs-review" }],
    ]);
});

test("the question before a stop is about the relays that still run", async ({ page }) => {
  await open(page);
  const dialog = page.locator("#stop-dialog");
  const heading = dialog.getByRole("heading");
  await item(page, "docs-scan").getByRole("button", { name: "Stop: docs-scan" }).click();
  await expect(heading).toHaveText("Stop docs-scan?");
  // It ends by itself: there is nothing left to ask.
  await push(page, { ...state, relays: [own, review] });
  await expect(dialog).toBeHidden();

  // The others end: the hive's own is the only one left.
  await item(page, "bees").getByRole("button", { name: "Stop: bees" }).click();
  await expect(heading).toHaveText("Stop bees?");
  await push(page, { ...state, relays: [own] });
  await expect(heading).toHaveText("Stop contributing?");
  await expect(dialog).toContainText("keeps running without a relay");
  await dialog.getByRole("button", { name: "Cancel" }).click();
  await page.getByRole("button", { name: "Stop contributing" }).click();
  await expect(heading).toHaveText("Stop contributing?");
  await dialog.getByRole("button", { name: "Finish the current task, then stop" }).click();
  expect(await calls(page)).toEqual([["quit", { finishFirst: true }]]);
});

test("the longest name of a relay stays in the question", async ({ page }) => {
  const long = "x".repeat(64);
  await open(page, { ...state, relays: [own, { ...scan, name: long }] });
  await item(page, long)
    .getByRole("button", { name: `Stop: ${long}` })
    .click();
  const dialog = page.locator("#stop-dialog");
  await expect(dialog.getByRole("heading")).toHaveText(`Stop ${long}?`);
  expect(await dialog.evaluate((it) => it.scrollWidth - it.clientWidth)).toBe(0);
});

test("after the question the focus is on the button it came from", async ({ page }) => {
  await open(page);
  await item(page, "docs-scan").getByRole("button", { name: "Stop: docs-scan" }).click();
  // The list is made again behind it.
  await push(page, { ...state, relays: [own, { ...scan, task: task("#121", 5) }, review] });
  await page.keyboard.press("Escape");
  const stop = item(page, "docs-scan").getByRole("button", { name: "Stop: docs-scan" });
  await expect(stop).toBeFocused();
});

test("only the relay that stops after its task says so", async ({ page }) => {
  const draining = { mode: "Draining", reason: noWork };
  const lastTask = { ...scan, ...draining, after_task: "Stop" };
  // "No new tasks" is on for the hive's own relay.
  await open(page, {
    ...state,
    ...draining,
    after_task: "Stop",
    relays: [{ ...own, ...draining }, lastTask, review],
  });
  await expect(page.locator("#all-summary-working")).toHaveText(
    "One relay stops when its task is done. The others keep going.",
  );
  await menu(page).getByRole("link", { name: "bees" }).click();
  await expect(page.locator("#why")).not.toContainText("when its task is done");
  await expect(page.locator("#no-new-tasks")).toBeEnabled();
  await expect(page.getByRole("button", { name: "Keep contributing" })).toBeHidden();
  await menu(page).getByRole("link", { name: "docs-scan" }).click();
  await expect(page.locator("#why")).toContainText("This relay stops when its task is done.");
  await expect(page.getByRole("button", { name: "Keep contributing" })).toBeVisible();
});

test("the command for agy opens the relay that waits for the sign-in", async ({ page }) => {
  const reason = { AgyNotSignedIn: { action: "Follow the steps on the Status page" } };
  await open(page, {
    ...state,
    relays: [own, scan, { ...review, mode: "NeedsAttention", reason }],
  });
  await menu(page).getByRole("link", { name: "docs-review" }).click();
  await expect(page.locator("#agy-command")).toContainText("hive-contributor-docs-review");
});

for (const [code, said] of [
  ["AgyNotSignedIn", "agy is not signed in. Choose Sign in."],
  ["AgySignInNeeded", "Waiting for agy: its sign-in, or its first usage reading. Choose Sign in."],
])
  for (const url of ["/simple-view", "/relays"])
    test(`${url} leads from a relay to the steps of its sign-in, ${code}`, async ({ page }) => {
      const reason = { [code]: { action: "Follow the steps on the Status page" } };
      const waits = { mode: "NeedsAttention", reason, task: null };
      const relays = [
        { ...own, ...waits },
        { ...review, ...waits },
      ];
      await open(page, { ...state, ...waits, relays }, url);
      const row = page.locator('li[data-relay="docs-review"]');
      await expect(row).toContainText(said);
      await expect(page.locator("main")).not.toContainText("Follow the steps");
      await expect(page.getByRole("link", { name: "Sign in: bees" })).toBeVisible();
      await row.getByRole("link", { name: "Sign in: docs-review" }).click();
      await expect(title(page)).toHaveText("docs-review");
      await expect(page.locator("#agy-command")).toContainText("hive-contributor-docs-review");
    });

test("Back leads to all the cards, and so does the end of the relay shown", async ({ page }) => {
  await open(page);
  await menu(page).getByRole("link", { name: "docs-scan" }).click();
  await expect(title(page)).toHaveText("docs-scan");
  await page.goBack();
  await expect(title(page)).toHaveText("Status");
  await expect(page.locator("#all-relays")).toBeVisible();
  await menu(page).getByRole("link", { name: "docs-scan" }).click();
  await push(page, { ...state, relays: [own, review] });
  await expect(title(page)).toHaveText("Status");
  await push(page, { ...state, relays: [own] });
  await expect(title(page)).toHaveText("Status");
  await expect(page.locator("#state-label")).toHaveText("Working");
});

test("the hive's own relay starts from its row while others run", async ({ page }) => {
  const stopped: object = { ...state, mode: "Idle", relay: null, task: null, relays: [scan] };
  await open(page, stopped);
  await expect(item(page, "bees").locator(".relay-card-state")).toHaveText("Not running");
  await item(page, "bees").getByRole("button", { name: "Start: bees" }).click();
  await expect.poll(() => calls(page)).toEqual([["start_contributing", null]]);

  // The first start downloads: the card for that stands above the others.
  await push(page, { ...stopped, starting: { relay: "bees", downloading: true, since: 1 } });
  await expect(item(page, "bees").locator(".relay-card-state")).toHaveText("Starting…");
  const [card, list] = await Promise.all(
    ["#slow-start .card", "#relay-rows"].map((box) => page.locator(box).boundingBox()),
  );
  expect(list!.y).toBeGreaterThanOrEqual(card!.y + card!.height + 12);
});

test("a screen reader hears what changed in the list, and nothing twice", async ({ page }) => {
  await open(page);
  await expect(title(page)).toHaveText("Status");
  await push(page, { ...state, relays: [own, { ...scan, task: task("#130", 0) }, review] });
  await expect(page.locator("#announce")).toHaveText(
    "docs-scan: Working. example-org/garden-app · #130.",
  );
});

test("a lost connection takes the list away", async ({ page }) => {
  await open(page);
  await expect(title(page)).toHaveText("Status");
  await page.evaluate(() => (window as unknown as Scripted).drop());
  await expect(title(page)).toHaveText("Status");
  await expect(page.locator("#state-label")).toHaveText("Not connected");
  await expect(menu(page)).toHaveCount(0);
  await expect(page.locator("#all-relays")).toBeHidden();
});

const long = "a".repeat(64);
for (const colorScheme of ["light", "dark"] as const) {
  test(`the list and a relay's page fit and are accessible, ${colorScheme}`, async ({ page }) => {
    await page.emulateMedia({ colorScheme });
    const more: State = { ...state, relays: [own, scan, { ...review, name: long }] };
    await open(page, more);
    await expect(title(page)).toHaveText("Status");
    const fits = async () => {
      for (const [width, height] of [
        [800, 600],
        [600, 500],
      ]) {
        await page.setViewportSize({ width, height });
        const over = await page.evaluate(() =>
          [".main", ".sidebar", "html"].map((name) => {
            const box = document.querySelector(name)!;
            return box.scrollWidth - box.clientWidth;
          }),
        );
        expect(over).toEqual([0, 0, 0]);
        expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
      }
    };
    await fits();
    // The narrow sidebar has no names, so the list is the way there.
    await expect(menu(page)).toBeHidden();
    await item(page, long).getByRole("link", { name: long, exact: true }).click();
    await expect(title(page)).toHaveText(long);
    await fits();
    await page.getByRole("link", { name: "Status", exact: true }).click();
    await expect(title(page)).toHaveText("Status");
  });
}
