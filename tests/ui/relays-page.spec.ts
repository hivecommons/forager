import { expect, test } from "@playwright/test";
import type { Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

// The look of the "Your relays" page, ui/relays.html, in ui/app.css: the
// sidebar, the list of relays, the form and the dialog, and that everything
// fits the window. What the controls do is in relays.spec.ts and
// relay-models.spec.ts.

const SCHEMES = ["light", "dark"] as const;

// The page colour app.css sets in each scheme.
const PAGE_COLOUR = { light: "rgb(247, 248, 250)", dark: "rgb(8, 11, 15)" };

// The main window as tauri.conf.json opens it, and its smallest size.
const WINDOW = { width: 800, height: 600 };
const SMALLEST = { width: 600, height: 500 };

const relay = { status: "working", isolation: "podman" };
const row = (name: string, more: object = {}) => ({
  name,
  mode: "Working",
  relay,
  task: { repository: "example-org/example-repo", issue_or_pr: "#124", elapsed_seconds: 360 },
  reason: null,
  quota: null,
  ...more,
});

const none = {
  mode: "Idle",
  reason: null,
  relay: null,
  hive: null,
  relay_model: null,
  relays: [],
  relay_roles: {},
};
// The hive's own relay and a named one work; a second named one is saved.
const working = {
  ...none,
  mode: "Working",
  relay,
  hive: { hub_url: "https://hub.example", hive_name: "example-hive" },
  relay_model: { model: "claude-opus-5-5", effort: "high" },
  relays: [row("example-hive"), row("docs-review", { role: "reviewer" })],
  relay_roles: { "docs-review": "reviewer", "docs-scan": "scanner" },
};
const saved = ["docs-review", "docs-scan"];
// The longest name hivectl takes, with nowhere to break it.
const longName = "a".repeat(64);
const long = {
  ...working,
  relays: [row("example-hive"), row(longName, { role: "b".repeat(64) })],
};

// The page with a scripted app: `get_state` answers with `state`, and `saved`
// is what hivectl lists as the hive's named relays. Every call is kept in
// `window.calls`.
const open = async (page: Page, state: object, saved: string[], url = "/relays") => {
  await page.addInitScript(
    ({ state, saved }) => {
      const calls: [string, unknown][] = [];
      const handlers = new Map<string, ((event: { payload: unknown }) => void)[]>();
      const answers: Record<string, unknown> = {
        get_state: state,
        joined_hives: [
          { name: "example-hive", hub: "", active: true, disabled: false, relays: saved },
        ],
        check_hive_rules: {
          can_start: false,
          why: null,
          accepted_models: ["claude-opus-5", "gpt-6-sol"],
          accepted_models_are_patterns: true,
          min_effort: "medium",
        },
        offered_models: {
          models: ["claude-opus-5-5", "claude-sonnet-5-5", "claude-fable-5-2"],
          all_answered: true,
        },
        open_help: null,
      };
      Object.assign(window, {
        calls,
        send(event: string, payload: unknown) {
          for (const handler of handlers.get(event) ?? []) handler({ payload });
        },
        __TAURI__: {
          core: {
            async invoke(command: string, args?: unknown) {
              calls.push([command, args]);
              if (command in answers) return answers[command];
              throw new Error(`The test has no answer for ${command}`);
            },
          },
          event: {
            async listen(event: string, handler: (event: { payload: unknown }) => void) {
              handlers.set(event, [...(handlers.get(event) ?? []), handler]);
              return () => {};
            },
          },
        },
      });
    },
    { state, saved },
  );
  await page.goto(url);
};

const send = (page: Page, event: string, payload: unknown) =>
  page.evaluate(
    ([event, payload]) =>
      (window as unknown as { send(e: unknown, p: unknown): void }).send(event, payload),
    [event, payload],
  );

const sidebar = (page: Page) => page.locator(".sidebar");
const foot = (page: Page) => page.locator("#sidebar-status");
const relayRow = (page: Page, name: string) =>
  page.getByRole("listitem").filter({ has: page.getByRole("heading", { name, exact: true }) });

// The boxes whose content does not fit sideways, and the controls past the
// window's edge.
const overflow = (page: Page) =>
  page.evaluate(() => {
    const name = (el: Element) => `${el.tagName.toLowerCase()}#${el.id}.${el.className}`;
    const boxes = [...document.querySelectorAll<HTMLElement>("*")].filter((el) => {
      if (el === document.documentElement || el === document.body) return true;
      const { overflowX, overflowY } = getComputedStyle(el);
      return (overflowX !== "visible" || overflowY !== "visible") && el.clientWidth > 1;
    });
    const controls = [...document.querySelectorAll("a, button, input, select")];
    return {
      wide: boxes.filter((el) => el.scrollWidth > el.clientWidth).map(name),
      cut: controls
        .filter((el) => el.getClientRects().length > 0)
        .filter((el) => el.getBoundingClientRect().right > window.innerWidth)
        .map(name),
    };
  });

test("the sidebar marks Status as the section, and its links and Help work", async ({ page }) => {
  await open(page, working, saved);
  await expect(sidebar(page)).toBeVisible();

  const nav = page.getByRole("navigation", { name: "Sections" });
  const status = nav.getByRole("link", { name: "Status", exact: true });
  // Status is the section this page belongs to, not the page itself.
  await expect(status).toHaveAttribute("aria-current", "true");
  await expect(status).toHaveCSS("font-weight", "600");
  await expect(nav.locator("[aria-current]")).toHaveCount(1);
  await expect(nav.locator(".nav-item")).toHaveText([
    "Status",
    "Activity",
    "Hives",
    "Preferences",
    "Help",
    "Feedback",
  ]);
  const hives = nav.getByRole("link", { name: "Hives", exact: true });
  await expect(hives).toHaveAttribute("href", "choose-hive.html");

  const help = nav.getByRole("link", { name: "Help", exact: true });
  await expect(help).toHaveAttribute("href", "help.html");

  await status.click();
  await expect(page.getByRole("heading", { name: "Status", level: 1 })).toBeVisible();
});

test("the foot of the sidebar follows what Forager is doing", async ({ page }) => {
  await open(page, working, saved);
  await expect(foot(page)).toHaveText(/^\s*2 of 2 working\s*example-hive\s*$/);
  await expect(foot(page)).toHaveAttribute("data-kind", "working");

  await send(page, "forager://state", {
    ...working,
    mode: "Paused",
    task: null,
    relays: [row("example-hive", { mode: "Paused", task: null })],
  });
  await expect(foot(page)).toHaveText(/^\s*Paused\s*example-hive\s*$/);
  await expect(foot(page)).toHaveAttribute("data-kind", "paused");

  await send(page, "forager://disconnected", null);
  await expect(foot(page)).toHaveText(/^\s*Not connected\s*$/);
  await expect(foot(page)).toHaveAttribute("data-kind", "disconnected");
  // The list stays as it was.
  await expect(relayRow(page, "docs-review")).toBeVisible();

  await send(page, "forager://state", working);
  await expect(foot(page)).toHaveText(/^\s*2 of 2 working\s*example-hive\s*$/);
});

test("each relay has a card, two side by side in a wide window", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await open(page, working, saved);
  const list = page.getByRole("region", { name: "Relays for example-hive" }).getByRole("list");
  await expect(list.getByRole("heading")).toHaveText(["example-hive", "docs-review", "docs-scan"]);
  const [own, review, scan] = ["example-hive", "docs-review", "docs-scan"].map((name) =>
    relayRow(page, name),
  );
  await expect(own).toHaveCSS("border-top-left-radius", "12px");
  const [left, right, below] = await Promise.all(
    [own, review, scan].map(async (card) => (await card.boundingBox())!),
  );
  expect([right.y, right.width, right.height]).toEqual([left.y, left.width, left.height]);
  expect(right.x).toBeGreaterThanOrEqual(left.x + left.width);
  expect(below.y).toBeGreaterThan(left.y + left.height);

  // One under the other in the smallest one, and the buttons stay on the card.
  await page.setViewportSize(SMALLEST);
  expect((await review.boundingBox())!.x).toBe((await own.boundingBox())!.x);
});

test("the hive's own relay has the buttons of every relay, but no Remove", async ({ page }) => {
  await open(page, working, saved);
  const buttons = (name: string) => relayRow(page, name).locator(".relay-actions > *");
  const runs = ["Pause", "Stop", "Open session", "Settings"];
  await expect(buttons("example-hive")).toHaveText(runs);
  await expect(buttons("docs-review")).toHaveText(runs);
  await expect(buttons("docs-scan")).toHaveText(["Start", "Settings", "Remove"]);
  await send(page, "forager://state", { ...working, mode: "Idle", relay: null, relays: [] });
  await expect(buttons("example-hive")).toHaveText(["Start", "Settings"]);
  // The service knows the hive's own relay as the one without a name.
  await relayRow(page, "example-hive").getByRole("button", { name: "Start" }).click();
  const calls = await page.evaluate(() => (window as unknown as { calls: unknown[] }).calls);
  expect(calls).toContainEqual(["start_contributing", {}]);
});

test("a hive whose name ends as a copy's does keeps its name and its settings", async ({
  page,
}) => {
  const hive = { hub_url: "https://hub.example", hive_name: "hive-v1.2" };
  const relays = [row("hive-v1.2"), row("hive-v1.2.2"), row("docs"), row("docs.2")];
  await open(page, { ...working, hive, relays }, []);
  await expect(relayRow(page, "hive-v1.2")).toBeVisible();
  const links = {
    "hive-v1.2": "hive-v1.2",
    "hive-v1.2 2": "hive-v1.2",
    docs: "docs",
    "docs 2": "docs",
  };
  for (const [shown, relay] of Object.entries(links))
    await expect(
      relayRow(page, shown).getByRole("link", { name: `Settings: ${shown}`, exact: true }),
    ).toHaveAttribute("href", `relay-settings.html?from=relays#${relay}`);
});

test("the boxes of the form stand two side by side, with Model name when asked for", async ({
  page,
}) => {
  await page.setViewportSize(WINDOW);
  await open(page, working, saved);
  const form = page.locator("#add-form");
  await expect(form).toHaveCSS("border-top-left-radius", "12px");
  const box = async (label: string) =>
    (await form.getByLabel(label, { exact: true }).boundingBox())!;
  const name = await box("Name");
  const role = await box("Agent role (optional)");
  const tool = await box("AI tool");
  const model = await box("Model");
  const effort = await box("Effort");
  expect([role.y, model.y]).toEqual([name.y, tool.y]);
  expect(tool.y).toBeGreaterThan(name.y + name.height);
  expect(effort.y).toBeGreaterThan(tool.y + tool.height);
  for (const { width } of [role, tool, model, effort]) expect(width).toBe(name.width);

  // "Another model…" puts the box to type it in under them, beside Effort.
  await form.getByLabel("Model", { exact: true }).selectOption("Another model…");
  const modelName = await box("Model name");
  expect([modelName.y, modelName.width]).toEqual([(await box("Effort")).y, model.width]);
  expect(modelName.y).toBeGreaterThan(model.y + model.height);
  expect((await box("Effort")).x).toBeGreaterThan(modelName.x + modelName.width);
});

test("the narrow window keeps the sidebar's icons and their names", async ({ page }) => {
  await page.setViewportSize(SMALLEST);
  await open(page, working, saved);
  await expect(sidebar(page).getByRole("link", { name: "Status", exact: true })).toBeVisible();
  await expect(sidebar(page).getByRole("link", { name: "Hives", exact: true })).toBeVisible();
  await expect(sidebar(page).getByRole("link", { name: "Help", exact: true })).toBeVisible();
  expect((await sidebar(page).boundingBox())?.width).toBeLessThan(60);
});

test("the look works under the app's content security policy", async ({ page }) => {
  // The policy of src-tauri/tauri.conf.json, for a page served over HTTP.
  await page.route("**/relays", async (route) => {
    const response = await route.fetch();
    await route.fulfill({
      response,
      headers: { ...response.headers(), "content-security-policy": "default-src 'self'" },
    });
  });
  const refused: string[] = [];
  page.on("console", (message) => {
    if (message.type() === "error") refused.push(message.text());
  });
  await open(page, working, saved);
  await expect(foot(page)).toHaveText(/^\s*2 of 2 working\s*example-hive\s*$/);
  await expect(relayRow(page, "docs-scan")).toBeVisible();
  expect(refused).toEqual([]);
});

const STATES = [
  { name: "no hive", state: none, saved: [], rows: [] },
  {
    name: "only the hive's own relay",
    state: { ...working, relays: [row("example-hive")] },
    saved: [],
    rows: ["example-hive"],
  },
  {
    name: "named relays",
    state: working,
    saved,
    rows: ["example-hive", "docs-review", "docs-scan"],
  },
  {
    name: "very long names",
    state: long,
    saved: [longName, "c".repeat(64)],
    rows: ["example-hive", longName, "c".repeat(64)],
  },
];

for (const colorScheme of SCHEMES) {
  test.describe(`${colorScheme} scheme`, () => {
    test.use({ colorScheme });

    for (const { name, state, saved, rows } of STATES) {
      test(`${name}: the page has the design, fits the window and is accessible`, async ({
        page,
      }) => {
        await page.setViewportSize(WINDOW);
        await open(page, state, saved);
        await expect(page.locator("#relays").getByRole("heading")).toHaveText(rows);
        await expect(page.locator("#no-hive")).toBeVisible({ visible: rows.length === 0 });
        await expect(page.locator("body")).toHaveCSS("background-color", PAGE_COLOUR[colorScheme]);
        // With every box of the form on the page.
        if (rows.length > 0)
          await page.getByLabel("Model", { exact: true }).selectOption("Another model…");

        for (const size of [WINDOW, SMALLEST]) {
          await page.setViewportSize(size);
          expect(await overflow(page)).toEqual({ wide: [], cut: [] });
          expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
        }

        // Buttons, section links and the boxes of the form are at least 32px high.
        const small = await page
          .locator(".btn:visible, .nav-item:visible, input:visible, select:visible")
          .evaluateAll((controls) =>
            controls
              .filter((el) => el.getBoundingClientRect().height < 32)
              .map((el) => el.outerHTML),
          );
        expect(small).toEqual([]);
      });
    }

    test("the remove dialog has the design and is accessible", async ({ page }) => {
      await page.setViewportSize(SMALLEST);
      await open(page, long, [longName, "c".repeat(64)]);
      const remove = relayRow(page, "c".repeat(64)).getByRole("button", { name: "Remove" });
      await remove.click();
      const dialog = page.getByRole("dialog", { name: "Remove this relay?" });
      await expect(dialog).toHaveCSS("border-top-left-radius", "12px");
      await expect(dialog.getByRole("button")).toHaveText(["Remove", "Cancel"]);
      await expect(dialog.getByRole("button", { name: "Cancel" })).toBeFocused();
      expect(await overflow(page)).toEqual({ wide: [], cut: [] });
      expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);

      // Cancel closes it and the keyboard focus is back on the relay's button.
      await dialog.getByRole("button", { name: "Cancel" }).click();
      await expect(dialog).toBeHidden();
      await expect(remove).toBeFocused();
    });
  });
}

test("the page and Help name no AI tool when they say who shares an account", async ({ page }) => {
  const shared = "Relays with the same AI tool share one account";
  await open(page, working, saved);
  await expect(page.getByRole("main")).toContainText(shared);
  await expect(page.getByRole("main")).not.toContainText("Claude Code account");

  await page.goto("/help/getting-started");
  await expect(page.locator("body")).toContainText(shared);
  await expect(page.locator("body")).not.toContainText("Claude Code account");
});
