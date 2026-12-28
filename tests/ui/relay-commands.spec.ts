import { expect, test } from "@playwright/test";
import type { Page } from "@playwright/test";

// What a press on the Status page asks for while several relays run, and what
// the page says when it fails.

const relay = { status: "working", isolation: "podman", version: "6.0.0" };
const task = (issue: string) => ({
  repository: "example-org/garden-app",
  issue_or_pr: issue,
  elapsed_seconds: 240,
  progress: null,
});
const row = (name: string, more: object = {}) => ({
  name,
  mode: "Working",
  relay,
  task: null,
  reason: null,
  quota: null,
  ...more,
});
const own = row("bees", { task: task("#495") });
const docs = row("docs", { task: task("#121") });
const stopped = { RelayStopped: { action: "Click Start to run it again" } };
const ended = row("docs", { mode: "NeedsAttention", relay: null, reason: stopped });
const state = {
  mode: "Working",
  reason: null as object | null,
  hive: { hub_url: "https://hub.example", hive_name: "bees" },
  relay: relay as object | null,
  task: task("#495") as object | null,
  quota: null,
  tool: "claude",
  setup: { consent: "Ok" },
  after_task: null as string | null,
  starting: null as object | null,
  relays: [own, docs],
  ended: [] as object[],
};

type Scripted = { calls: [string, unknown][] };

// `refusals` has what each command that is refused answers, and `pending` is a
// command without an answer.
const open = async (
  page: Page,
  first: object,
  { url = "/simple-view", refusals = {} as Record<string, string>, pending = "" } = {},
) => {
  await page.addInitScript(
    ({ first, refusals, pending }) => {
      const calls: [string, unknown][] = [];
      Object.assign(window, {
        calls,
        __TAURI__: {
          core: {
            async invoke(command: string, args?: unknown) {
              if (command === "joined_hives") return [{ name: "bees", active: true }];
              if (command === "finished_tasks") throw "Not running";
              if (command !== "get_state") calls.push([command, args ?? null]);
              if (command === pending) return new Promise(() => {});
              if (refusals[command]) throw refusals[command];
              return first;
            },
          },
          event: { listen: async () => () => {} },
        },
      });
    },
    { first, refusals, pending },
  );
  await page.goto(url);
};
const calls = (page: Page) => page.evaluate(() => (window as unknown as Scripted).calls);
const item = (page: Page, name: string) => page.locator(`#relay-rows li[data-relay="${name}"]`);
const error = (page: Page) => page.locator("#error");

test("Resume lending in the list asks for every relay that ran until the restart", async ({
  page,
}) => {
  const reason = {
    LendingPausedAfterRestart: {
      action: "Resume lending on the Status page starts bees and scan again",
    },
  };
  const paused = { ...state, mode: "NeedsAttention", reason, relay: null, task: null };
  await open(page, { ...paused, relays: [docs] }, { pending: "start_contributing" });
  await item(page, "bees").getByRole("button", { name: "Resume lending: bees" }).click();
  expect(await calls(page)).toEqual([["start_contributing", { resume: true }]]);
  await expect(item(page, "bees")).toContainText("Starting…");
});

test("the page of a relay that ended says when its Start has to wait", async ({ page }) => {
  const starting = { relay: "scan", downloading: true, since: 1 };
  await open(
    page,
    { ...state, relays: [own], ended: [ended], starting },
    { url: "/simple-view#relay=docs" },
  );
  const start = page.getByRole("button", { name: "Start contributing" });
  await expect(start).toHaveAttribute("aria-disabled", "true");
  await expect(page.locator("#state-label")).toHaveText("Needs attention");
});

test("the page of a relay that ended says that it starts", async ({ page }) => {
  const starting = { relay: "docs", downloading: true, since: 1 };
  await open(
    page,
    { ...state, relays: [own], ended: [ended], starting },
    { url: "/simple-view#relay=docs" },
  );
  await expect(page.locator("#state-label")).toHaveText("Starting…");
});

test("what a row could not do is said with the name of its relay", async ({ page }) => {
  const refusals = {
    pause: "hivectl did not answer",
    start_contributing: "hivectl did not answer",
  };
  await open(page, { ...state, relays: [own, docs, row("docs.2")] }, { refusals });
  await item(page, "docs.2").getByRole("button", { name: "Pause: docs 2" }).click();
  await expect(error(page)).toHaveText("Could not pause docs 2: hivectl did not answer");
  await open(page, { ...state, relays: [own], ended: [ended] }, { refusals });
  await item(page, "docs").getByRole("button", { name: "Start: docs" }).click();
  await expect(error(page)).toHaveText("Could not start docs: hivectl did not answer");
});

test("a failed start in a low row is said in view", async ({ page }) => {
  await page.setViewportSize({ width: 600, height: 500 });
  const numbers = [2, 3, 4, 5, 6, 7, 8, 9];
  const copies = numbers.map((n) => row(`bees.${n}`, { task: task(`#${n}`) }));
  await open(
    page,
    { ...state, relays: [own, ...copies], ended: [ended] },
    { refusals: { start_contributing: "hivectl did not answer" } },
  );
  const start = item(page, "docs").getByRole("button", { name: "Start: docs" });
  await start.evaluate((button) => button.scrollIntoView({ block: "end" }));
  await expect(error(page)).not.toBeInViewport();
  await start.click();
  await expect(error(page)).toContainText("hivectl did not answer");
  await expect(error(page)).toBeInViewport();
});

test("a start fails for the reason that the hive's own relay shows, and that is said", async ({
  page,
}) => {
  const reason = { HiveUnreachable: { action: "Check the network" } };
  const trouble = { mode: "NeedsAttention", reason, task: null };
  await open(
    page,
    { ...state, ...trouble, relays: [{ ...own, ...trouble }], ended: [ended] },
    { refusals: { start_contributing: "Could not reach the hive" } },
  );
  await item(page, "docs").getByRole("button", { name: "Start: docs" }).click();
  await expect(error(page)).toHaveText("Could not start docs: Could not reach the hive");
});

test("the quit dialog has the command for the relay that did not stop", async ({ page }) => {
  const off = { ...relay, status: "stopped" };
  const reason = { RelayStopFailed: { action: "Choose Stop to try again" } };
  await open(
    page,
    {
      ...state,
      mode: "Idle",
      relay: off,
      task: null,
      relays: [
        { ...own, mode: "Idle", relay: off, task: null },
        row("docs.2", { mode: "NeedsAttention", reason }),
      ],
    },
    {
      refusals: {
        quit_forager: "The relay docs 2 could not be stopped; it may still take work",
      },
    },
  );
  await page.getByRole("link", { name: "Quit Forager" }).click();
  await page.locator("#quit button:visible").filter({ hasText: /quit/i }).first().click();
  await expect(page.locator("#quit-problem")).toContainText(
    'The relay docs 2 could not be stopped; it may still take work. If you quit anyway, a relay may keep running without Forager and use your AI quota. "hivectl relay stop docs.2" in a terminal stops it.',
  );
});

const noWork = { NoWork: { action: "Wait for work to become available" } };
const stops = { mode: "Draining", reason: noWork, after_task: "Stop" };

for (const [name, other] of [
  ["docs", "bees"],
  ["bees", "docs"],
])
  test(`Keep contributing on the page of ${name} keeps only that relay`, async ({ page }) => {
    const waits = { ...state, ...stops, relays: [own, docs].map((row) => ({ ...row, ...stops })) };
    await open(page, waits, { url: `/simple-view#relay=${name}` });
    await page.getByRole("button", { name: "Keep contributing" }).click();
    expect(await calls(page)).toEqual([["keep_contributing", { relay: name }]]);
    // In the list it is for all of them.
    await page.locator(".nav-relays").getByRole("link", { name: "All relays" }).click();
    await expect(item(page, other)).toBeVisible();
    await page.getByRole("button", { name: "Keep contributing" }).click();
    expect((await calls(page))[1]).toEqual(["keep_contributing", null]);
  });

test("the page of a copy too many has no Keep contributing", async ({ page }) => {
  const copy = { ...row("docs.2", { task: task("#9") }), ...stops };
  const fewer = { ...state, after_task: "Stop", relays: [own, docs, copy] };
  await open(page, fewer, { url: "/simple-view#relay=docs.2" });
  await expect(page.locator("#why")).toHaveText(
    "This relay stops when its task is done, because you chose fewer copies.",
  );
  await expect(page.getByRole("button", { name: "Keep contributing" })).toHaveCount(0);
  await page.locator(".nav-relays").getByRole("link", { name: "All relays" }).click();
  await expect(page.locator("#stop-hint")).toContainText("One relay stops");
  await expect(page.getByRole("button", { name: "Keep contributing" })).toHaveCount(0);
});
