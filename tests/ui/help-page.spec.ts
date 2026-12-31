import { expect, test } from "@playwright/test";
import type { Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

// The Help page of the app window, which scripts/build-help.mjs builds from
// ui/help.html and docs/, and the same documents in the Help window.

const SCHEMES = ["light", "dark"] as const;

// The page colour app.css sets in each scheme.
const PAGE_COLOUR = { light: "rgb(247, 248, 250)", dark: "rgb(8, 11, 15)" };

// The main window as tauri.conf.json opens it, and its smallest size.
const WINDOW = { width: 800, height: 600 };
const SMALLEST = { width: 600, height: 500 };

const idle = {
  mode: "Idle",
  reason: null,
  relay: null,
  task: null,
  quota: null,
  hive: { hub_url: "https://alpha.example", hive_name: "alpha" },
  setup: { consent: "Ok" },
};

// The page with a scripted app: `get_state` answers with `state`, or fails when
// it is null, and `open_help` answers. Every call is kept in `window.calls`.
const open = async (page: Page, url: string, state: object | null = idle) => {
  await page.addInitScript((state) => {
    const calls: [string, unknown][] = [];
    const handlers = new Map<string, (event: { payload: unknown }) => void>();
    Object.assign(window, {
      calls,
      send: (event: string, payload: unknown) => handlers.get(event)?.({ payload }),
      __TAURI__: {
        core: {
          async invoke(command: string, args?: unknown) {
            calls.push([command, args]);
            if (command === "get_state" && state !== null) return state;
            if (command === "open_help") return null;
            throw new Error(`The test has no answer for ${command}`);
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
  }, state);
  await page.setViewportSize(WINDOW);
  await page.goto(url);
};

const send = (page: Page, event: string, payload: unknown) =>
  page.evaluate(
    ([event, payload]) =>
      (window as unknown as { send(e: unknown, p: unknown): void }).send(event, payload),
    [event, payload],
  );

// What the page asked `open_help` for, one entry for each time it asked.
const helpAsked = (page: Page) =>
  page.evaluate(() =>
    (window as unknown as { calls: [string, unknown][] }).calls
      .filter(([command]) => command === "open_help")
      .map(([, args]) => args),
  );

const title = (page: Page) => page.getByRole("heading", { level: 1 });
const sections = (page: Page) => page.getByRole("navigation", { name: "Sections" });
const topics = (page: Page) => page.getByRole("navigation", { name: "Help topics" });

test("Help in the sidebar leads to the Help page, the same on every page", async ({ page }) => {
  // The markup of each file, but for the marked section and the line breaks.
  const sidebar = async (file: string) => {
    const html = await (await page.request.get(file)).text();
    const markup = html.match(/<header class="sidebar">[\s\S]*?<\/header>/)?.[0] ?? "";
    return markup.replace(/ aria-current="(page|true)"/, "").replace(/\s+/g, " ");
  };
  const status = await sidebar("/simple-view.html");
  expect(status).toContain('href="help.html"');
  const help = [
    "/help.html",
    "/help-troubleshooting.html",
    "/help-permissions.html",
    "/help-what-you-agreed-to.html",
  ];
  for (const file of [
    "/activity.html",
    "/choose-hive.html",
    "/preferences.html",
    "/relays.html",
    "/feedback.html",
    ...help,
  ])
    expect(await sidebar(file), file).toBe(status);

  await open(page, "/simple-view");
  await sections(page).getByRole("link", { name: "Help", exact: true }).click();
  await expect(title(page)).toHaveText("Help");
  await expect(sections(page).locator("[aria-current]")).toHaveText("Help");
  await expect(sections(page).locator("[aria-current]")).toHaveAttribute("aria-current", "page");
});

test("the topics and the links between documents stay in the page", async ({ page }) => {
  await open(page, "/help");

  const names = ["Getting started", "Troubleshooting", "Permissions", "What you agreed to"];
  await expect(topics(page).getByRole("listitem")).toHaveText(names);
  await expect(topics(page).locator("[aria-current]")).toHaveText("Getting started");

  const document = page.getByRole("article");
  await document.getByRole("link", { name: "Permissions", exact: true }).click();
  await expect(document.getByRole("heading", { level: 2 })).toHaveText("Forager Permissions");
  await expect(topics(page).locator("[aria-current]")).toHaveText("Permissions");
  await expect(title(page)).toHaveText("Help");

  await topics(page).getByRole("link", { name: "Troubleshooting" }).click();
  await expect(document.getByRole("heading", { level: 2 })).toHaveText("Troubleshooting");

  // A link to a section moves the page and the keyboard there.
  const diagnostics = page.getByRole("heading", { name: "Diagnostics", exact: true });
  await expect(diagnostics).not.toBeInViewport();
  await document.getByRole("link", { name: "diagnostics", exact: true }).first().click();
  await expect(diagnostics).toBeInViewport({ ratio: 1 });
  await expect(diagnostics).toBeFocused();
});

test("a table's rows are lists that fit the smallest window", async ({ page }) => {
  await open(page, "/help-troubleshooting");
  await page.setViewportSize(SMALLEST);
  const document = page.getByRole("article");
  const row = document.locator("dl").filter({ hasText: "RELAY_PAUSE_FAILED" });
  const names = ["The window says", "The log says", "Code", "What it means and what to do"];
  await expect(row.locator("dt")).toHaveText(names);
  await expect(row.locator("dd").nth(2)).toHaveText("RELAY_PAUSE_FAILED");
  // The code is on one line.
  expect((await row.locator("dd").nth(2).boundingBox())!.height).toBeLessThan(30);
  await expect(document.locator("table")).toHaveCount(0);
});

test("Open in a separate window opens the same topic and section", async ({ page }) => {
  await open(page, "/help-troubleshooting");
  await expect(page.locator("#sidebar-state")).toHaveText("Idle");
  const separate = page.getByRole("button", { name: "Open in a separate window" });
  await separate.click();
  await expect.poll(() => helpAsked(page)).toEqual([{ page: "troubleshooting", section: null }]);

  await page.getByRole("article").getByRole("link", { name: "diagnostics" }).first().click();
  await expect(page).toHaveURL(/#diagnostics$/);
  await separate.click();
  await expect
    .poll(async () => (await helpAsked(page))[1])
    .toEqual({ page: "troubleshooting", section: "diagnostics" });
});

test.describe("What you agreed to", () => {
  // In New York it is still the day before.
  test.use({ timezoneId: "America/New_York" });
  const agreed = { ...idle, consent_given_at: Date.UTC(2026, 11, 27, 2) / 1000 };
  const first = (page: Page) => page.getByRole("article").locator("p").first();
  const ALWAYS =
    "You agree to this once, for every hive you choose and every AI tool. Forager asks again only when what it says changes.";
  const NOT_YET = "You have not agreed to this yet. Forager asks you before any task runs.";

  test("says when, by the clock of this computer", async ({ page }) => {
    await open(page, "/help", agreed);
    await topics(page).getByRole("link", { name: "What you agreed to" }).click();
    await expect(page.getByRole("heading", { level: 2 })).toHaveText("What you agreed to");
    await expect(first(page)).toHaveText(
      "You agreed to this on 26 December 2026, for every hive you choose and every AI tool.",
    );
    await expect(page.getByRole("article").locator("ol > li")).toHaveCount(4);
  });

  test("follows an agreement given while it is open", async ({ page }) => {
    const missing = { ...idle, setup: { consent: { Missing: { fix: "" } } } };
    await open(page, "/help-what-you-agreed-to", missing);
    await expect(first(page)).toHaveText(NOT_YET);
    await send(page, "forager://state", agreed);
    await expect(first(page)).toContainText("You agreed to this on 26 December 2026");
  });

  test("names no date when Forager has none to give", async ({ page }) => {
    // The service does not answer, or does not say when; the Help window never asks.
    for (const [url, state] of [
      ["/help-what-you-agreed-to", null],
      ["/help-what-you-agreed-to", idle],
      ["/help/what-you-agreed-to", agreed],
    ] as const) {
      await open(page, url, state);
      if (state === idle) await expect(page.locator("#sidebar-state")).toHaveText("Idle");
      await expect(first(page)).toHaveText(ALWAYS);
    }
  });

  test("the other topics keep their first paragraph", async ({ page }) => {
    await open(page, "/help-permissions", agreed);
    await expect(page.locator("#sidebar-state")).toHaveText("Idle");
    await expect(page.getByRole("article")).not.toContainText("You agreed to this on");
  });
});

test("Report a problem is a plain link to a new issue", async ({ page }) => {
  for (const url of ["/help", "/help/getting-started"]) {
    await open(page, url);
    await expect(topics(page).getByRole("link", { name: "Report a problem" })).toHaveAttribute(
      "href",
      "https://github.com/hivecommons/forager/issues/new/choose",
    );
  }
});

test("the foot of the sidebar follows the state", async ({ page }) => {
  await open(page, "/help");
  const foot = page.locator("#sidebar-status");
  await expect(foot).toHaveText(/^\s*Idle\s*alpha\s*$/);
  await send(page, "forager://state", { ...idle, mode: "Paused" });
  await expect(foot).toHaveText(/^\s*Paused\s*alpha\s*$/);
  await send(page, "forager://disconnected", null);
  await expect(foot).toHaveText(/^\s*Not connected\s*$/);

  await open(page, "/help", null);
  await expect(foot).toHaveText(/^\s*Not connected\s*$/);
});

// The boxes whose content does not fit sideways, and the links and buttons past
// the window's edge.
const overflow = (page: Page) =>
  page.evaluate(() => {
    const name = (el: Element) => `${el.tagName.toLowerCase()}#${el.id}.${el.className}`;
    const boxes = [...document.querySelectorAll<HTMLElement>("*")].filter((el) => {
      if (el === document.documentElement || el === document.body) return true;
      return getComputedStyle(el).overflowX !== "visible" && el.clientWidth > 1;
    });
    const parts = [...document.querySelectorAll("a, button, dl, article")];
    return {
      wide: boxes.filter((el) => el.scrollWidth > el.clientWidth).map(name),
      cut: parts.filter((el) => el.getBoundingClientRect().right > window.innerWidth).map(name),
    };
  });

const DOCUMENTS = [
  { url: "/help", sidebar: true },
  { url: "/help-troubleshooting", sidebar: true },
  { url: "/help-permissions", sidebar: true },
  { url: "/help-what-you-agreed-to", sidebar: true },
  { url: "/help/getting-started", sidebar: false },
  { url: "/help/troubleshooting", sidebar: false },
  { url: "/help/permissions", sidebar: false },
  { url: "/help/what-you-agreed-to", sidebar: false },
];

for (const colorScheme of SCHEMES) {
  test.describe(`${colorScheme} scheme`, () => {
    test.use({ colorScheme });

    for (const { url, sidebar } of DOCUMENTS) {
      test(`${url} has the design, fits the window and is accessible`, async ({ page }) => {
        await open(page, url);

        const pageBackground = page.locator(sidebar ? "body" : ".window");
        await expect(pageBackground).toHaveCSS("background-color", PAGE_COLOUR[colorScheme]);
        await expect(page.locator(".sidebar")).toHaveCount(sidebar ? 1 : 0);
        await expect(topics(page).locator("[aria-current]")).toHaveCount(1);

        for (const size of [WINDOW, SMALLEST]) {
          await page.setViewportSize(size);
          expect(await overflow(page)).toEqual({ wide: [], cut: [] });
          expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
        }
      });
    }
  });
}

test("the sidebar keeps its time and restores its saved width after narrowing", async ({
  page,
}) => {
  await open(page, "/help.html");
  const sidebar = page.locator(".sidebar");
  const edge = page.getByRole("separator", { name: "Width of the menu" });
  const time = sidebar.locator(".sidebar-clock-time");
  const date = sidebar.locator(".sidebar-clock-date");

  await expect(time).toHaveText(/\d/);
  await expect(date).toBeVisible();
  await edge.focus();
  await edge.press("Home");
  await expect(sidebar).toHaveCSS("width", "160px");
  await edge.press("End");
  await expect(sidebar).toHaveCSS("width", "400px");

  await page.setViewportSize(SMALLEST);
  await expect(edge).toBeHidden();
  await expect(time).toBeVisible();
  await expect(date).toBeHidden();
  await page.setViewportSize(WINDOW);
  await expect(sidebar).toHaveCSS("width", "400px");

  await page.goto("/activity.html");
  await expect(sidebar).toHaveCSS("width", "400px");
});

test("Escape cancels a drag with the mouse and a double click restores the default", async ({
  page,
}) => {
  await open(page, "/help.html");
  const sidebar = page.locator(".sidebar");
  const edge = page.getByRole("separator", { name: "Width of the menu" });

  // A width away from both the minimum and the default, kept by the keys.
  await edge.focus();
  await edge.press("End");
  await expect(sidebar).toHaveCSS("width", "400px");

  // The middle of the edge, which follows the width it stands at.
  const middle = async () => {
    const { x, y, width, height } = (await edge.boundingBox())!;
    return { x: x + width / 2, y: y + height / 2 };
  };

  // A drag with the mouse, with a resize key pressed in the middle of it:
  // that key must not become the width Escape returns to.
  const grab = await middle();
  await page.mouse.move(grab.x, grab.y);
  await page.mouse.down();
  await page.mouse.move(grab.x + 60, grab.y, { steps: 5 });
  await edge.press("ArrowLeft");
  await page.keyboard.press("Escape");
  // Back over the edge before the mouse comes up, so nothing under the
  // dragged-over part of the page is clicked.
  await page.mouse.move(grab.x, grab.y);
  await page.mouse.up();
  await expect(sidebar).toHaveCSS("width", "400px");

  // A double click on the edge restores the 188-pixel default and keeps it.
  const onEdge = await middle();
  await page.mouse.dblclick(onEdge.x, onEdge.y);
  await expect(sidebar).toHaveCSS("width", "188px");
  await page.goto("/activity.html");
  await expect(sidebar).toHaveCSS("width", "188px");
});
