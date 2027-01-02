import { contentSecurityPolicy, expect, test } from "./scripted-service.ts";
import type { Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

// The look of the Hives page, ui/choose-hive.html, in ui/app.css: the sidebar,
// the chosen hive's card, the list of hives, and that everything fits the
// window. What the controls do is in choose-hive.spec.ts and the specs beside
// it.

const SCHEMES = ["light", "dark"] as const;

// The page colour app.css sets in each scheme.
const PAGE_COLOUR = { light: "rgb(247, 248, 250)", dark: "rgb(8, 11, 15)" };

// Standard and compact browser viewports.
const WINDOW = { width: 800, height: 600 };
const SMALLEST = { width: 600, height: 500 };
// The smallest window in which Start is there without scrolling.
const FIRST_SCREEN = { width: 1280, height: 600 };

const hub = "https://hub.example";
const hive = (name: string, more: object = {}) => ({
  name,
  title: null,
  description: `What ${name} works on`,
  open_work: 3,
  hub_url: `wss://${name}.example/contribute`,
  needs_access: false,
  joined: false,
  ...more,
});
const chosenHive = hive("alpha", {
  title: "Alpha hive",
  description: "Works on alpha, its tools and its documentation.",
  open_work: 14,
  joined: true,
});
const others = [
  hive("beta", { needs_access: true }),
  hive("gamma", { online: false }),
  hive("delta", { joined: true, open_work: 0 }),
  hive("epsilon", { open_work: null }),
];

const idle = {
  mode: "Idle",
  reason: null,
  relay: null,
  task: null,
  quota: null,
  quota_reserve_percent: 20,
  relay_model: { model: "claude-opus-5-5", effort: "high" },
  setup: { consent: "Ok" },
  hive: { hub_url: chosenHive.hub_url, hive_name: "alpha" },
};
const noHive = { ...idle, hive: null, relay_model: null };
const noConsent = {
  ...idle,
  setup: { consent: { Missing: { fix: "Agree to the statement." } } },
};
const working = {
  ...idle,
  mode: "Working",
  relay: {
    isolation: "podman",
    status: "working",
    model: { model: "claude-sonnet-5-5", effort: "low" },
  },
  task: { repository: "example-org/example-repo", issue_or_pr: "#123", elapsed_seconds: 60 },
};

// Names and texts with and without spaces, longer than the window is wide.
const unbroken = "a-hive-name-without-a-single-space-".repeat(4);
const sentence = "A long description of what this hive works on. ".repeat(8).trim();
const longHives = [
  hive(unbroken, { title: unbroken, description: sentence, joined: true }),
  hive("wordy", { title: "A hive with a long name ".repeat(6).trim(), description: sentence }),
  hive("closed", { title: unbroken + "2", description: unbroken.repeat(3), needs_access: true }),
];
const long = {
  ...idle,
  relay_model: { model: "claude-model-".repeat(10), effort: "high" },
  hive: { hub_url: longHives[0].hub_url, hive_name: unbroken },
};

// The page with a scripted service that has `state` and a hub with `hives`.
// Without a state the service does not answer.
const open = async (
  page: Page,
  state: object | null,
  hives: object[] = [chosenHive, ...others],
) => {
  await page.addInitScript(
    ({ state, hives, hub }) => {
      const handlers = new Map<string, ((event: { payload: unknown }) => void)[]>();
      const answers: Record<string, unknown> = {
        get_state: state,
        default_hub: hub,
        list_hub_hives: hives,
        joined_hives: (hives as { name: string; hub_url: string; joined: boolean }[])
          .filter((hive) => hive.joined)
          .map(({ name, hub_url }) => ({ name, hub: hub_url, active: true, disabled: false })),
        offered_models: { models: ["claude-opus-5-5", "claude-sonnet-5-5"], all_answered: true },
        check_hive_rules: {
          can_start: true,
          why: null,
          accepted_models: ["claude-opus-5-5", "claude-sonnet-5-5"],
          min_effort: "medium",
        },
      };
      Object.assign(window, {
        send(event: string, payload: unknown) {
          for (const handler of handlers.get(event) ?? []) handler({ payload });
        },
        foragerTest: {
          core: {
            async invoke(command: string) {
              if (answers[command]) return answers[command];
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
    { state, hives, hub },
  );
  await page.goto("/choose-hive");
  await expect(page.locator("#hives h3")).toHaveCount(hives.length);
};

const send = (page: Page, event: string, payload: unknown) =>
  page.evaluate(
    ([event, payload]) =>
      (window as unknown as { send(e: unknown, p: unknown): void }).send(event, payload),
    [event, payload],
  );

const card = (page: Page) => page.locator("#setup .card");
const row = (page: Page, name: string) =>
  page.locator("#hives li").filter({ has: page.getByRole("heading", { name, exact: true }) });
const startButton = (page: Page) => page.getByRole("button", { name: "Start", exact: true });
const consentButton = (page: Page) => page.locator("#btn-consent");

// The boxes whose content does not fit sideways; an ellipsis is a cut on
// purpose. `cut` names the controls past the window's edge.
const overflow = (page: Page) =>
  page.evaluate(() => {
    const name = (el: Element) => `${el.tagName.toLowerCase()}#${el.id}.${el.className}`;
    const boxes = [...document.querySelectorAll<HTMLElement>("*")].filter((el) => {
      if (el === document.documentElement || el === document.body) return true;
      const { overflowX, overflowY, textOverflow } = getComputedStyle(el);
      const clips = overflowX !== "visible" || overflowY !== "visible";
      // A field shows the start of a long text.
      const field = el.matches("input, select");
      return clips && !field && textOverflow !== "ellipsis" && el.clientWidth > 1;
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

test("the menu's edge takes the mouse over its whole width on the Hives page", async ({
  page,
}) => {
  await open(page, working);
  const edge = page.getByRole("separator", { name: "Width of the menu" });
  const box = (await edge.boundingBox())!;
  const y = box.y + box.height / 2;
  // Every pixel of the edge, not only the ones left of the page.
  for (let dx = 0.5; dx < box.width; dx++) {
    const hit = await page.evaluate(
      ([x, y]) => document.elementFromPoint(x, y)?.getAttribute("role"),
      [box.x + dx, y],
    );
    expect(hit, `pixel ${dx} of the edge`).toBe("separator");
  }
  const sidebar = page.locator(".sidebar");
  const before = (await sidebar.boundingBox())!.width;
  await page.mouse.move(box.x + box.width - 0.5, y);
  await page.mouse.down();
  await page.mouse.move(box.x + box.width + 59.5, y, { steps: 5 });
  await page.mouse.up();
  expect((await sidebar.boundingBox())!.width).toBeGreaterThan(before + 40);
});

test("the sidebar is the Status page's, with Hives as the current page", async ({ page }) => {
  await open(page, working);
  const nav = page.getByRole("navigation", { name: "Sections" });
  const hives = nav.getByRole("link", { name: "Hives", exact: true });
  await expect(hives).toHaveAttribute("aria-current", "page");
  await expect(nav.locator("[aria-current]")).toHaveCount(1);

  // The same markup in both files, but for the current page.
  const sidebar = async (file: string) => {
    const html = await (await page.request.get(file)).text();
    const markup = html.match(/<header class="sidebar">[\s\S]*?<\/header>/)?.[0] ?? "";
    return markup.replace(' aria-current="page"', "");
  };
  expect(await sidebar("/choose-hive.html")).toBe(await sidebar("/simple-view.html"));

  await nav.getByRole("link", { name: "Status", exact: true }).click();
  await expect(page.getByRole("heading", { name: "Status", level: 1 })).toBeVisible();
});

test("the foot of the sidebar follows the state", async ({ page }) => {
  await open(page, working);
  const foot = page.locator("#sidebar-status");
  await expect(foot).toHaveText(/^\s*Working\s*alpha\s*$/);
  await expect(foot).toHaveAttribute("data-kind", "working");

  await send(page, "forager://disconnected", null);
  await expect(foot).toHaveText(/^\s*Not connected\s*$/);
  await expect(foot).toHaveAttribute("data-kind", "disconnected");

  await send(page, "forager://state", idle);
  await expect(foot).toHaveText(/^\s*Idle\s*alpha\s*$/);
  await expect(foot).toHaveAttribute("data-kind", "idle");
});

test("the sidebar says when the service does not answer", async ({ page }) => {
  await open(page, null);
  await expect(page.locator("#sidebar-status")).toHaveText(/^\s*Not connected\s*$/);
});

test("the chosen hive has a card with its choices and Start, on the first screen", async ({
  page,
}) => {
  await page.setViewportSize(FIRST_SCREEN);
  await open(page, idle);
  await expect(card(page).locator(".card-title")).toHaveText("Alpha hive");
  await expect(card(page).locator(".chip")).toHaveText("Chosen");
  await expect(card(page).locator(".card-meta")).toHaveText("14 open tasks");
  await expect(card(page).locator("#chosen-description")).toHaveText(chosenHive.description);

  for (const label of ["Model", "Effort", "Agent role (optional)"])
    await expect(card(page).getByLabel(label, { exact: true })).toBeVisible();
  await expect(card(page).getByLabel("Model name")).toBeHidden();
  await expect(card(page).getByRole("link", { name: "Run more than one relay" })).toBeVisible();

  // Agreed to already, so nothing about it is here: Help has it. Start is the
  // primary button, and the only one.
  await expect(startButton(page)).toBeEnabled();
  await expect(card(page).locator(".btn-primary")).toHaveText(["Start"]);
  await expect(consentButton(page)).toBeHidden();
  await expect(card(page).locator("#consent-status")).toBeHidden();
  await expect(startButton(page)).toBeInViewport({ ratio: 1 });
});

test("without consent, reading the statement is the card's primary button", async ({ page }) => {
  await page.setViewportSize(WINDOW);
  await open(page, noConsent);
  await expect(card(page).locator("#consent-status")).toHaveText(
    "Before any task runs, read and agree to what Forager will do.",
  );
  await expect(consentButton(page)).toHaveText("Read what Forager will do");
  await expect(consentButton(page)).toHaveClass(/\bbtn-primary\b/);
  await expect(consentButton(page)).toBeInViewport({ ratio: 1 });
  await expect(startButton(page)).toBeDisabled();

  // Once it is given, there is nothing left to read here.
  await send(page, "forager://state", idle);
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  await expect(startButton(page)).toBeEnabled();
  await expect(consentButton(page)).toBeHidden();
});

test("without a chosen hive there is the list and no card", async ({ page }) => {
  await open(page, noHive);
  await expect(page.locator("#hives.row-list > .row")).toHaveCount(5);
  await expect(card(page)).toBeHidden();
  await expect(startButton(page)).toBeHidden();
});

test("a chosen hive that is not on the hub's list has a card with its name", async ({ page }) => {
  await open(page, idle, others);
  await expect(card(page).locator(".card-title")).toHaveText("alpha");
  await expect(card(page).locator(".card-meta")).toHaveText("");
  await expect(card(page).locator("#chosen-description")).toHaveText("");
});

test("each hive has a row with its name, what it works on, its open work and its buttons", async ({
  page,
}) => {
  await page.setViewportSize(WINDOW);
  await open(page, idle);
  await expect(page.locator("#hives .row-meta")).toHaveText([
    "14 open tasks",
    "3 open tasks",
    "Offline. 3 open tasks",
    "No open work right now",
    "Open work unknown",
  ]);
  await expect(row(page, "Alpha hive").getByRole("button")).toHaveText(["Chosen"]);
  await expect(row(page, "beta").getByRole("button")).toHaveText([
    "Request access in the browser",
    "Join beta",
  ]);
  await expect(row(page, "beta")).toContainText("request access on the hub's hive list first");
  await expect(row(page, "gamma").getByRole("button")).toBeDisabled();
  await expect(row(page, "delta").getByRole("button")).toHaveText(["Work for delta"]);
  await expect(page.locator("#joined.row-list h3")).toHaveText(["alpha", "delta"]);
});

test("Start stays under the pointer when a line above it appears while it is pressed", async ({
  page,
}) => {
  await page.setViewportSize(SMALLEST);
  await open(page, idle);
  await expect(page.locator(".sidebar")).toBeVisible();
  await page.getByLabel("Effort").focus();
  await startButton(page).evaluate((button) => button.scrollIntoView({ block: "center" }));
  // The sidebar does not scroll with the page.
  expect(await page.evaluate(() => window.scrollY)).toBeGreaterThan(0);
  expect((await page.locator(".sidebar").boundingBox())?.y).toBe(0);
  const before = (await startButton(page).boundingBox())!;
  await page.mouse.move(before.x + before.width / 2, before.y + before.height / 2);
  await page.mouse.down();

  await send(page, "forager://state", { ...idle, update_available: "9.9.9" });
  await expect(page.locator("#relay-status")).toContainText("Forager 9.9.9 is available");
  const after = (await startButton(page).boundingBox())!;
  expect(Math.abs(after.y - before.y)).toBeLessThanOrEqual(1);
  await page.mouse.up();
  // The click counted: what Start did is said beside it.
  await expect(page.locator("#btn-start + #status")).toContainText("Could not");
});

test("an available update names Forager's releases page as a link", async ({ page }) => {
  await open(page, idle);
  await send(page, "forager://state", { ...idle, update_available: "9.9.9" });
  await expect(page.locator("#relay-status")).toContainText(
    "Forager 9.9.9 is available. Download it from Forager's releases page and install it over this one.",
  );
  await expect(page.locator("#relay-status a")).toHaveAttribute(
    "href",
    "https://github.com/hivecommons/forager/releases",
  );
});

test("the look works under the app's content security policy", async ({ page }) => {
  // The policy of the standard test viewport, for a page served over HTTP.
  await page.route("**/choose-hive", async (route) => {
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
  await open(page, idle);
  await expect(card(page)).toHaveCSS("border-top-left-radius", "12px");
  expect(refused).toEqual([]);
});

const STATES = [
  { name: "no hive chosen", state: noHive },
  { name: "a chosen hive", state: idle },
  { name: "a running relay", state: working },
  { name: "consent missing", state: noConsent },
  { name: "long names and texts", state: long, hives: longHives },
];

for (const colorScheme of SCHEMES) {
  test.describe(`${colorScheme} scheme`, () => {
    test.use({ colorScheme });

    for (const { name, state, hives } of STATES) {
      test(`${name}: the page has the design, fits the window and is accessible`, async ({
        page,
      }) => {
        await page.setViewportSize(WINDOW);
        await open(page, state, hives);
        await expect(page.locator("body")).toHaveCSS("background-color", PAGE_COLOUR[colorScheme]);
        if (state.hive !== null && state !== noConsent)
          await expect(startButton(page)).toBeEnabled();

        for (const size of [WINDOW, SMALLEST]) {
          await page.setViewportSize(size);
          expect(await overflow(page)).toEqual({ wide: [], cut: [] });
          expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
          if (state.hive !== null) {
            await startButton(page).scrollIntoViewIfNeeded();
            await expect(startButton(page)).toBeInViewport({ ratio: 1 });
          }
        }

        // Buttons, section links, lists and fields are at least 32px high.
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
  });
}

test("the lists of hives are grids of cards that fit the width of the page", async ({ page }) => {
  await page.setViewportSize({ width: 1400, height: 900 });
  await open(page, { ...idle, hive: { hub_url: chosenHive.hub_url, hive_name: "alpha" } });
  const grid = page.locator("#hives");
  await expect(grid).toHaveCSS("display", "grid");
  const cards = grid.locator("li.hive-card");
  await expect(cards).toHaveCount(others.length + 1);
  // Several cards side by side on a wide page.
  const first = await cards.nth(0).boundingBox();
  const second = await cards.nth(1).boundingBox();
  expect(second!.y).toBeCloseTo(first!.y, 0);
  expect(second!.x).toBeGreaterThan(first!.x + first!.width - 1);
  await expect(cards.first()).toHaveCSS("border-top-width", "1px");
  // One column on a narrow page, and nothing wider than the page.
  await page.setViewportSize(SMALLEST);
  const narrow = await cards.nth(1).boundingBox();
  expect(narrow!.x + narrow!.width).toBeLessThanOrEqual(SMALLEST.width);
});

test("long text wraps inside its card and the page is never wider than the window", async ({
  page,
}) => {
  await open(page, long, longHives);
  for (const size of [{ width: 1280, height: 900 }, SMALLEST]) {
    await page.setViewportSize(size);
    const cards = page.locator("#hives li.hive-card, #joined li.hive-card");
    expect(await cards.count()).toBeGreaterThan(0);
    const overflow = await page.evaluate(() => {
      const bad: string[] = [];
      for (const card of document.querySelectorAll<HTMLElement>("li.hive-card")) {
        const edge = card.getBoundingClientRect().right;
        for (const el of card.querySelectorAll<HTMLElement>("*")) {
          if (el.getBoundingClientRect().right > edge + 0.5) bad.push(el.className || el.tagName);
        }
      }
      const root = document.documentElement;
      return { bad, wide: root.scrollWidth > root.clientWidth };
    });
    expect(overflow.bad).toEqual([]);
    expect(overflow.wide).toBe(false);
  }
});
