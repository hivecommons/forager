import { contentSecurityPolicy, expect, test } from "./scripted-service.ts";
import type { Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

// The look of the Status page, ui/simple-view.html, in ui/app.css: the
// sidebar, the cards of each state, and that everything fits the window. What
// the controls do is in simple-view.spec.ts, stop.spec.ts and quit.spec.ts.

const SCHEMES = ["light", "dark"] as const;

// The page colour app.css sets in each scheme.
const PAGE_COLOUR = { light: "rgb(247, 248, 250)", dark: "rgb(8, 11, 15)" };

// The colours of a hive's own pages in their normal look, which app.css takes.
const LOOK = {
  light: {
    card: "rgb(255, 255, 255)",
    button: "rgb(154, 95, 11)",
    buttonText: "rgb(255, 255, 255)",
    link: "rgb(37, 99, 235)",
  },
  dark: {
    card: "rgb(18, 25, 34)",
    button: "rgb(244, 199, 95)",
    buttonText: "rgb(8, 11, 15)",
    link: "rgb(128, 191, 255)",
  },
};

// Standard and compact browser viewports.
const WINDOW = { width: 800, height: 600 };
const SMALLEST = { width: 600, height: 500 };

const noWork = { NoWork: { action: "Wait for work to become available" } };
const relay = {
  hive_name: "example-hive",
  status: "working",
  isolation: "podman",
  version: "6.0.0",
};
const task = {
  repository: "example-org/example-repo",
  issue_or_pr: "#123",
  elapsed_seconds: 1080,
  progress: "Running the tests",
};

const working = {
  mode: "Working",
  reason: null,
  hive: { hub_url: "https://hub.example", hive_name: "example-hive" },
  relay,
  task,
  quota: {
    tool: "Claude Code",
    percent_remaining: 28,
    reserve_percent: 25,
    window_reset_seconds: null,
  },
  relay_model: { model: "claude-opus-5-5", effort: "high" },
};
const paused = {
  ...working,
  mode: "Paused",
  reason: { Paused: { action: "Click Resume to continue" } },
};
const waiting = { ...working, mode: "Idle", reason: noWork, task: null };
const stopped = { ...waiting, relay: { ...relay, status: "stopped" } };
const attention = {
  ...waiting,
  mode: "NeedsAttention",
  reason: { LoginExpired: { which: "github", action: "Sign in to GitHub again from the app" } },
};

// The page with a scripted app. `get_state` answers with `state`, or fails
// when it is null. Every call is kept in `window.calls`.
const open = async (page: Page, state: object | null, url = "/simple-view") => {
  await page.addInitScript((state) => {
    const calls: [string, unknown][] = [];
    const handlers = new Map<string, ((event: { payload: unknown }) => void)[]>();
    Object.assign(window, {
      calls,
      send(event: string, payload: unknown) {
        for (const handler of handlers.get(event) ?? []) handler({ payload });
      },
      foragerTest: {
        core: {
          async invoke(command: string, args?: unknown) {
            // The page asks once what hivectl has saved for the hive.
            if (command === "joined_hives") return [];
            calls.push([command, args]);
            if (command === "get_state" && state !== null) return state;
            if (command === "open_help") return null;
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
  }, state);
  await page.goto(url);
};

const send = (page: Page, event: string, payload: unknown) =>
  page.evaluate(
    ([event, payload]) =>
      (window as unknown as { send(e: unknown, p: unknown): void }).send(event, payload),
    [event, payload],
  );

const sidebar = (page: Page) => page.locator(".sidebar");
const banner = (page: Page) => page.locator("#state");

// The boxes whose content does not fit: `wide` sideways, `tall` downwards. An
// ellipsis is a cut on purpose. `cut` names the controls past the window's edge.
const overflow = (page: Page) =>
  page.evaluate(() => {
    const name = (el: Element) => `${el.tagName.toLowerCase()}#${el.id}.${el.className}`;
    const boxes = [...document.querySelectorAll<HTMLElement>("*")].filter((el) => {
      if (el === document.documentElement || el === document.body) return true;
      const { overflowX, overflowY, textOverflow } = getComputedStyle(el);
      const clips = overflowX !== "visible" || overflowY !== "visible";
      return clips && textOverflow !== "ellipsis" && el.clientWidth > 1;
    });
    const controls = [...document.querySelectorAll("a, button, input, summary, meter")];
    return {
      wide: boxes.filter((el) => el.scrollWidth > el.clientWidth).map(name),
      tall: boxes.filter((el) => el.scrollHeight > el.clientHeight).map(name),
      cut: controls
        .filter((el) => el.getClientRects().length > 0)
        .filter((el) => el.getBoundingClientRect().right > window.innerWidth)
        .map(name),
    };
  });

test("the sidebar leads to Status, Hives and Help", async ({ page }) => {
  await open(page, working);
  await expect(page.locator("#state-label")).toHaveText("Working");

  const nav = page.getByRole("navigation", { name: "Sections" });
  const status = nav.getByRole("link", { name: "Status", exact: true });
  await expect(status).toHaveAttribute("aria-current", "page");
  await expect(nav.locator("[aria-current]")).toHaveCount(1);
  const hives = nav.getByRole("link", { name: "Hives", exact: true });
  await expect(hives).toHaveAttribute("href", "choose-hive.html");
  // Only what works today: no link to a page that does not exist yet.
  await expect(nav.locator(".nav-item")).toHaveText([
    "Status",
    "Activity",
    "Hives",
    "Preferences",
    "Help",
    "Feedback",
  ]);

  const help = nav.getByRole("link", { name: "Help", exact: true });
  await expect(help).toHaveAttribute("href", "help.html");

  // The foot of the sidebar says what Forager is doing, and for which hive.
  await expect(page.locator("#sidebar-status")).toHaveText(/^\s*Working\s*example-hive\s*$/);
  await expect(page.locator("#sidebar-status")).toHaveAttribute("data-kind", "working");
});

test("the sidebar goes to the Hives page, and that page comes back", async ({ page }) => {
  await open(page, working);
  const hives = sidebar(page).getByRole("link", { name: "Hives", exact: true });
  await expect(hives).toBeVisible();
  await hives.click();
  await expect(page.getByRole("heading", { name: "Choose a hive", level: 1 })).toBeVisible();
  await page.getByRole("link", { name: "See what Forager is doing" }).click();
  await expect(page.getByRole("heading", { name: "Status", level: 1 })).toBeVisible();
  await expect(page.locator("#state-label")).toHaveText("Working");
});

test("the narrow window keeps the sidebar's icons and their names", async ({ page }) => {
  await page.setViewportSize(SMALLEST);
  await open(page, working);
  await expect(sidebar(page).getByRole("link", { name: "Status", exact: true })).toBeVisible();
  await expect(sidebar(page).getByRole("link", { name: "Hives", exact: true })).toBeVisible();
  await expect(sidebar(page).getByRole("link", { name: "Help", exact: true })).toBeVisible();
  expect((await sidebar(page).boundingBox())?.width).toBeLessThan(60);
});

test("while a task runs the banner has it, and the cards have the usage, hive and tool", async ({
  page,
}) => {
  await open(page, working);
  await expect(page.getByRole("region", { name: "Working", exact: true })).toBeVisible();
  await expect(banner(page).locator('dd[data-field="repository"]')).toBeVisible();
  await expect(banner(page).locator('dd[data-field="task"]')).toBeVisible();
  await expect(banner(page)).toContainText(/Running for\s*18 min/);
  await expect(banner(page).getByRole("button", { name: "Pause" })).toBeVisible();

  const usage = page.getByRole("region", { name: "Claude Code usage" });
  await expect(usage).toContainText("28% left");
  await expect(usage).toContainText("Forager stops taking tasks when 25% is left");
  const bar = usage.getByRole("meter", { name: "Claude Code usage" });
  // The bar fills with what is used, and the marker stands at the reserve.
  expect(await bar.evaluate((el: HTMLMeterElement) => [el.value, el.high, el.max])).toEqual([
    72, 75, 100,
  ]);
  const track = (await bar.boundingBox())!;
  const mark = (await usage.locator(".usage-meter-reserve").boundingBox())!;
  expect((mark.x + mark.width / 2 - track.x) / track.width).toBeCloseTo(0.75, 1);

  const stats = page.locator(".stat-row");
  await expect(stats).toContainText(/Hive\s*example-hive\s*Choose another/);
  await expect(stats).toContainText(
    /AI tool\s*Claude Code\s*Chosen: claude-opus-5-5 · effort high/,
  );
  // The rest is one click away.
  await expect(page.locator('dd[data-field="isolation"]')).toBeHidden();
  await page.getByText("Details", { exact: true }).click();
  await expect(page.locator('dd[data-field="isolation"]')).toBeVisible();
  await expect(page.locator('dd[data-field="quota"]')).toBeVisible();
});

test("the AI tool has the name contributors know it by, not the service's", async ({ page }) => {
  await open(page, { ...waiting, quota: { ...working.quota, tool: "claude" } });
  await expect(page.locator("#usage-title")).toHaveText("Claude Code usage");
  await expect(page.locator('dd[data-field="tool"]')).toHaveText("Claude Code");
});

test("the page shows no usage, tool or task it was not told about", async ({ page }) => {
  await open(page, { ...waiting, quota: null, relay_model: null });
  await expect(page.locator("#state-label")).toHaveText("Idle");
  await expect(sidebar(page)).toBeVisible();
  await expect(page.locator("#usage")).toBeHidden();
  await expect(page.locator("#tool-card")).toBeHidden();
  await expect(page.locator("#task")).toBeHidden();
  await page.getByText("Details", { exact: true }).click();
  await expect(page.locator('dd[data-field="quota"]')).toHaveText("Not measured yet");
});

test("a lost connection clears the cards, and the next state brings them back", async ({
  page,
}) => {
  await open(page, working);
  await expect(page.locator("#usage")).toBeVisible();
  await send(page, "forager://disconnected", null);

  await expect(page.locator("#sidebar-status")).toHaveText(/^\s*Not connected\s*$/);
  await expect(banner(page).getByRole("button", { name: "Restart service" })).toBeVisible();
  for (const id of ["usage", "tool-card", "task", "details-card"])
    await expect(page.locator(`#${id}`)).toBeHidden();
  await expect(page.locator('dd[data-field="hive"]')).toHaveText("—");
  // The way to the hives stays.
  await expect(page.getByRole("link", { name: "Choose a hive" })).toBeVisible();

  await send(page, "forager://state", working);
  for (const id of ["usage", "tool-card", "task", "details-card"])
    await expect(page.locator(`#${id}`)).toBeVisible();
  await expect(page.locator('dd[data-field="hive"]')).toHaveText("example-hive");
});

test("the look works under the app's content security policy", async ({ page }) => {
  // The policy of the standard test viewport, for a page served over HTTP.
  await page.route("**/simple-view", async (route) => {
    const response = await route.fetch();
    await route.fulfill({
      response,
      headers: { ...response.headers(), "content-security-policy": contentSecurityPolicy },
    });
  });
  const refused: string[] = [];
  page.on("console", (message) => {
    if (message.type() === "error") refused.push(message.text());
  });
  await open(page, working);
  await expect(page.locator("#state-label")).toHaveText("Working");
  await expect(page.locator("#usage-meter")).toHaveCSS("--reserve", "25%");
  expect(refused).toEqual([]);
});

// Each state's name on the page and the buttons in its banner. Everything down
// to "Stop contributing" fits the 800 x 600 window, with "Recent work" below
// it.
interface Shown {
  name: string;
  state: object | null;
  label: string;
  actions: string[];
}
const STATES: Shown[] = [
  { name: "waiting", state: waiting, label: "Idle", actions: ["Pause"] },
  { name: "working", state: working, label: "Working", actions: ["Pause"] },
  { name: "paused", state: paused, label: "Paused", actions: ["Resume"] },
  {
    name: "needs attention",
    state: attention,
    label: "Needs attention",
    actions: ["Open setup checklist", "Pause"],
  },
  { name: "stopped", state: stopped, label: "Idle", actions: ["Start contributing"] },
  {
    name: "not connected",
    state: null,
    label: "Not connected",
    actions: ["Restart service", "Pause"],
  },
];

for (const colorScheme of SCHEMES) {
  test.describe(`${colorScheme} scheme`, () => {
    test.use({ colorScheme });

    for (const { name, state, label, actions } of STATES) {
      test(`${name}: the page has the design, fits the window and is accessible`, async ({
        page,
      }) => {
        await page.setViewportSize(WINDOW);
        await open(page, state);
        await expect(page.locator("#state-label")).toHaveText(label);
        await expect(page.locator("body")).toHaveCSS("background-color", PAGE_COLOUR[colorScheme]);
        await expect(banner(page).locator(".btn:visible")).toHaveText(actions);

        // Every control for the relay is on screen in the window as it opens,
        // and nothing is cut off sideways in the smallest window.
        const found = await overflow(page);
        expect(found).toMatchObject({ wide: [], cut: [] });
        await expect(page.locator("#btn-stop")).toBeInViewport({ ratio: 1 });
        expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);

        await page.setViewportSize(SMALLEST);
        expect(await overflow(page)).toMatchObject({ wide: [], cut: [] });
        expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);

        // Buttons, section links, the switch and Details are at least 32px high.
        const small = await page
          .locator(".btn:visible, .nav-item:visible, input:visible, summary:visible")
          .evaluateAll((controls) =>
            controls
              .filter((el) => el.getBoundingClientRect().height < 32)
              .map((el) => el.outerHTML),
          );
        expect(small).toEqual([]);
      });
    }

    test("the page has the look of a hive's own pages", async ({ page }) => {
      const look = LOOK[colorScheme];
      await page.setViewportSize(WINDOW);
      await open(page, stopped);
      const main = page.getByRole("button", { name: "Start contributing" });
      await expect(main).toHaveCSS("background-color", look.button);
      await expect(main).toHaveCSS("color", look.buttonText);
      await expect(main).toHaveCSS("border-top-left-radius", "6px");
      await expect(banner(page)).toHaveCSS("background-color", look.card);
      await expect(banner(page)).toHaveCSS("border-top-left-radius", "12px");
      await expect(page.locator("body")).toHaveCSS("font-family", /^"?Inter"?, /);

      // The current section has a bar at its left edge; the others have none.
      const nav = page.getByRole("navigation");
      const bar = `${look.link} 3px 0px 0px 0px inset`;
      await expect(nav.getByRole("link", { name: "Status" })).toHaveCSS("box-shadow", bar);
      await expect(nav.getByRole("link", { name: "Hives" })).toHaveCSS("box-shadow", "none");
    });

    test("the stop dialog has the design and is accessible", async ({ page }) => {
      await page.setViewportSize(SMALLEST);
      await open(page, working);
      await page.getByRole("button", { name: "Stop contributing" }).click();
      const dialog = page.getByRole("dialog", { name: "Stop contributing?" });
      await expect(dialog).toHaveCSS("border-top-left-radius", "12px");
      await expect(dialog.getByRole("button")).toHaveText([
        "Finish the current task, then stop",
        "Hand the task back and stop now",
        "Cancel",
      ]);
      expect(await overflow(page)).toMatchObject({ wide: [], cut: [] });
      expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
    });
  });
}
