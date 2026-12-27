import { readFileSync } from "node:fs";
import { expect, test } from "@playwright/test";
import type { Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

// The window that shows a relay's live session, and the buttons that open it.

const { csp } = JSON.parse(readFileSync("src-tauri/tauri.conf.json", "utf8")).app.security;

const screenOf = (...lines: string[]) => ({
  columns: 200,
  rows: 50,
  cursor: [2, 1],
  lines: [...lines, ...Array(50 - lines.length).fill("")],
});
const live = (...lines: string[]) => ({
  relay: "Bees",
  isolation: "docker",
  state: "live",
  snapshot: screenOf(...lines),
});
const stopped = { relay: "Bees", isolation: null, state: "stopped", snapshot: null };
const noAnswer = { relay: "Bees", isolation: "docker", state: "no_answer", snapshot: null };
const noScreen = { relay: "Bees", isolation: "docker", state: "no_screen", snapshot: null };
const krun = { relay: "Bees", isolation: "krun", state: "closed", snapshot: null };

type Scripted = { calls: string[]; copied: string[]; view: unknown; running: number; most: number };

// The window with a scripted app, under the app's content security policy.
// Each look at the session gets `view`; "fails" is a look that fails. Time
// stands still but for `page.clock`.
const open = async (page: Page, view: object | "fails", clipboard: "works" | "fails" = "works") => {
  await page.clock.install();
  await page.route("**/session", async (route) => {
    const response = await route.fetch();
    await route.fulfill({
      response,
      headers: { ...response.headers(), "content-security-policy": csp },
    });
  });
  await page.addInitScript(
    ({ view, clipboard }) => {
      const app = { calls: [], copied: [], view, running: 0, most: 0, takes: 0 } as {
        calls: string[];
        copied: string[];
        view: unknown;
        running: number;
        most: number;
        takes: number;
      };
      document.addEventListener("securitypolicyviolation", (event) =>
        app.calls.push(`refused: ${event.violatedDirective}`),
      );
      Object.defineProperty(navigator, "clipboard", {
        value: {
          async writeText(text: string) {
            if (clipboard === "fails") throw new Error("not allowed");
            app.copied.push(text);
          },
        },
      });
      Object.assign(window, {
        app,
        __TAURI__: {
          core: {
            async invoke(command: string) {
              app.calls.push(command);
              app.running += 1;
              app.most = Math.max(app.most, app.running);
              if (app.takes) await new Promise((done) => setTimeout(done, app.takes));
              app.running -= 1;
              if (app.view === "fails") throw "No answer";
              return app.view;
            },
          },
        },
      });
    },
    { view, clipboard },
  );
  await page.goto("/session");
};
const app = (page: Page) => page.evaluate(() => (window as unknown as { app: Scripted }).app);
const set = (page: Page, change: object) =>
  page.evaluate(
    (change) => Object.assign((window as unknown as { app: object }).app, change),
    change,
  );
/// The next look at the session, after a wait of `seconds`, gets `view`.
const next = async (page: Page, view: object | "fails", seconds = 1) => {
  await set(page, { view });
  await page.clock.runFor(seconds * 1000);
};

const seen = (page: Page) => page.getByRole("status").first();
const session = (page: Page) => page.getByRole("region", { name: "Session of Bees" });
const terminal = (page: Page) => page.locator("details", { hasText: "Use your own terminal" });

test("the window shows what the session shows, and follows it", async ({ page }) => {
  await open(page, live("\x1b[31mReading\x1b[39m the issue", "> "));
  await expect(page.getByRole("heading", { name: "Bees" })).toBeVisible();
  await expect(page).toHaveTitle("Forager — Session of Bees");
  await expect(seen(page)).toHaveText("Watching. Keys you press here do nothing.");
  await expect(session(page)).toContainText("Reading the issue");
  await expect(session(page).getByText("Reading", { exact: true })).toHaveCSS(
    "color",
    "rgb(240, 113, 120)",
  );
  await expect(page.locator("#cursor")).toBeVisible();

  await next(page, live("Running the tests"));
  await expect(session(page)).toContainText("Running the tests");
  await expect(session(page)).not.toContainText("Reading");
  expect((await app(page)).calls.filter((call) => call !== "session_view")).toEqual([]);
});

test("a copy has the name the pages show, and its commands have hivectl's", async ({ page }) => {
  await open(page, { ...live("ready"), relay: "Bees.2" });
  await expect(page.getByRole("heading", { name: "Bees 2", exact: true })).toBeVisible();
  await expect(page).toHaveTitle("Forager — Session of Bees 2");
  await expect(page.getByRole("region", { name: "Session of Bees 2" })).toContainText("ready");
  await expect(page.locator("#watch-command")).toContainText("hive-contributor-bees.2 ");
  await next(page, { ...stopped, relay: "Bees.2" });
  await expect(seen(page)).toHaveText(/^Bees 2 is not running\./);
});

test("nothing typed in the window goes anywhere", async ({ page }) => {
  await open(page, live("ready"));
  await expect(session(page)).toContainText("ready");
  await session(page).click();
  await page.keyboard.type("hello");
  await page.keyboard.press("Enter");
  await page.keyboard.press("Control+c");
  await page.clock.runFor(1000);
  await expect(session(page)).not.toContainText("hello");
  expect(new Set((await app(page)).calls)).toEqual(new Set(["session_view"]));
  await expect(page.locator("input:visible, textarea:visible, [contenteditable]")).toHaveCount(0);
});

test("a stopped relay is said to be stopped, and is shown again when it runs", async ({ page }) => {
  await open(page, live("working"));
  await expect(session(page)).toContainText("working");
  await next(page, stopped);
  await expect(seen(page)).toHaveText(
    "Bees is not running. Its session shows here when it runs again.",
  );
  await expect(session(page)).toBeHidden();
  // The commands stay: they work again when it runs again.
  await expect(terminal(page)).toBeVisible();
  await next(page, live("back at work"));
  await expect(session(page)).toContainText("back at work");
});

test("a session that does not answer is tried again, less and less often", async ({ page }) => {
  await open(page, live("working"));
  await expect(session(page)).toContainText("working");
  await next(page, noAnswer);
  await expect(seen(page)).toHaveText("The session does not answer. Connecting again…");
  // Its last screen stays for a moment, and then would only mislead.
  await expect(session(page)).toContainText("working");
  await page.clock.runFor(2000 + 4000);
  await expect(seen(page)).toHaveText(
    "Forager cannot read the session of Bees. It keeps trying. The commands below may still work.",
  );
  await expect(session(page)).toBeHidden();

  // From here a look every ten seconds.
  await page.clock.runFor(8000);
  const before = (await app(page)).calls.length;
  await page.clock.runFor(30_000);
  expect((await app(page)).calls.length - before).toBe(3);

  await next(page, live("working again"), 10);
  await expect(session(page)).toContainText("working again");
});

test("without the background service the window says so", async ({ page }) => {
  await open(page, "fails");
  await expect(seen(page)).toHaveText(
    "Forager's background service does not answer. Connecting again…",
  );
  await expect(session(page)).toBeHidden();
  await next(page, live("working"), 2);
  await expect(session(page)).toContainText("working");
});

test("it looks once a second, one look at a time, and slower when a look is slow", async ({
  page,
}) => {
  await open(page, live("working"));
  await expect(session(page)).toContainText("working");
  const looks = async (seconds: number) => {
    const before = (await app(page)).calls.length;
    // One step at a time: an answer needs a moment of real time to be shown.
    for (let i = 0; i < seconds * 4; i++) await page.clock.runFor(250);
    return (await app(page)).calls.length - before;
  };
  expect(await looks(5)).toBe(5);
  await set(page, { takes: 2000 });
  // Two seconds for the look and eight of rest.
  expect(await looks(21)).toBeLessThanOrEqual(3);
  expect((await app(page)).most).toBe(1);
});

test("it does not look while the window cannot be seen", async ({ page }) => {
  await open(page, live("working"));
  await expect(session(page)).toContainText("working");
  const hide = (hidden: boolean) =>
    page.evaluate((hidden) => {
      Object.defineProperty(document, "hidden", { value: hidden, configurable: true });
      document.dispatchEvent(new Event("visibilitychange"));
    }, hidden);
  await hide(true);
  const before = (await app(page)).calls.length;
  await page.clock.runFor(60_000);
  expect((await app(page)).calls.length).toBe(before);
  await set(page, { view: live("still working") });
  await hide(false);
  await expect(session(page)).toContainText("still working");
});

test("text that tries to be more than text stays text", async ({ page }) => {
  await open(
    page,
    live(
      "<img src=x onerror=alert(1)><b>bold</b> &amp;",
      "\x1b]8;;https://evil.example/\x1b\\a link\x1b]8;;\x1b\\",
      "\x1b]0;evil title\x07\x1b]52;c;ZXZpbA==\x07\x1b[6n\x1b[c after",
      "\x1b[38;2;1;2;999;;;mcolour",
      "\u202eright to left",
      "x".repeat(100_000),
      "broken \ufffd\ufffd",
    ),
  );
  await expect(session(page)).toContainText("<img src=x onerror=alert(1)><b>bold</b> &amp;");
  await expect(session(page)).toContainText("a link");
  await expect(session(page)).toContainText(" after");
  await expect(session(page)).not.toContainText("evil");
  const tags = await page.evaluate(() => [
    ...new Set([...document.querySelectorAll("#lines *")].map((el) => el.tagName)),
  ]);
  expect(tags.sort()).toEqual(["DIV", "SPAN"]);
  await expect(page).toHaveTitle("Forager — Session of Bees");
  const { calls, copied } = await app(page);
  expect(copied).toEqual([]);
  // Also not refused by the content security policy: nothing tried.
  expect(new Set(calls)).toEqual(new Set(["session_view"]));
  expect(await page.evaluate(() => document.querySelectorAll("#screen .screen-line").length)).toBe(
    50,
  );
});

test("the commands for a terminal are there to copy", async ({ page }) => {
  await open(page, live("working"));
  await terminal(page).locator("summary").click();
  await expect(terminal(page)).toContainText(
    "hold Ctrl and press B, let go of both, then press the d key alone, without Shift",
  );
  await expect(terminal(page)).toContainText("Do not just close the terminal");
  await expect(terminal(page)).toContainText("does not answer the AI's questions for you");
  const [watch, control] = await terminal(page).locator("code").allTextContents();
  expect(watch).toContain("docker exec -it hive-contributor-bees sh -c '");
  expect(control).toBe("docker exec -it hive-contributor-bees tmux attach -t contributor");
  await terminal(page).getByRole("button", { name: "Copy" }).nth(0).click();
  await expect(page.locator("#copied")).toHaveText("Copied.");
  await terminal(page).getByRole("button", { name: "Copy" }).nth(1).click();
  await expect.poll(async () => (await app(page)).copied).toEqual([watch, control]);
});

test("a command is selected when the clipboard cannot be written", async ({ page }) => {
  await open(page, live("working"), "fails");
  await terminal(page).locator("summary").click();
  await terminal(page).getByRole("button", { name: "Copy" }).nth(1).click();
  await expect(page.locator("#copied")).toHaveText(
    "The command is selected: press Ctrl+C to copy it.",
  );
  expect(await page.evaluate(() => String(window.getSelection()))).toBe(
    "docker exec -it hive-contributor-bees tmux attach -t contributor",
  );
});

test("a relay in a krun microVM has only its console", async ({ page }) => {
  await open(page, krun);
  await expect(seen(page)).toHaveText(
    "Bees runs in a krun microVM, and Forager cannot look inside. Use the command below.",
  );
  await terminal(page).locator("summary").click();
  await expect(terminal(page).locator("code:visible")).toHaveText([
    "podman attach hive-contributor-bees",
  ]);
  await expect(terminal(page)).toContainText("press Ctrl+P, then Ctrl+Q");
});

test("a relay that works without a screen says so, with the command for its log", async ({
  page,
}) => {
  await open(page, noScreen);
  const says =
    "The AI of Bees works without a screen, so there is no session to show. The command below shows what the relay does.";
  await expect(seen(page)).toHaveText(says);
  await expect(session(page)).toBeHidden();
  await expect(page.getByRole("button", { name: "Take control" })).toBeDisabled();

  await terminal(page).locator("summary").click();
  await expect(terminal(page).locator("code:visible")).toHaveText(["hivectl relay logs Bees"]);
  await expect(terminal(page).locator("p:visible")).toHaveText([
    "Ctrl+C ends this view, not the relay.",
  ]);
  await terminal(page).getByRole("button", { name: "Copy" }).click();
  await expect(page.locator("#copied")).toHaveText("Copied.");
  expect((await app(page)).copied).toEqual(["hivectl relay logs Bees"]);

  // It is no failure: it stays so, and a relay with a screen is shown again.
  await next(page, noScreen, 30);
  await expect(seen(page)).toHaveText(says);
  await next(page, live("working"));
  await expect(session(page)).toContainText("working");
  await expect(terminal(page).locator("code:visible")).toHaveCount(2);
});

for (const colorScheme of ["light", "dark"] as const)
  for (const [width, height] of [
    [1000, 700],
    [800, 600],
    [600, 400],
  ])
    test(`a relay without a screen fits ${width} x ${height} and is accessible, ${colorScheme}`, async ({
      page,
    }) => {
      await page.emulateMedia({ colorScheme });
      await page.setViewportSize({ width, height });
      await open(page, noScreen);
      await expect(seen(page)).toContainText("works without a screen");
      for (const opened of [false, true]) {
        await terminal(page).evaluate((el: HTMLDetailsElement, opened) => {
          el.open = opened;
        }, opened);
        // The page itself never scrolls: the screen and the commands do.
        const over = await page.evaluate(() => {
          const page = document.documentElement;
          return [page.scrollWidth - page.clientWidth, page.scrollHeight - page.clientHeight];
        });
        expect(over).toEqual([0, 0]);
        await page.clock.resume();
        const { violations } = await new AxeBuilder({ page }).analyze();
        expect(violations.map((violation) => violation.id)).toEqual([]);
      }
    });

test("the keyboard reaches the session and leaves it, and it is not read out", async ({ page }) => {
  await open(page, live("working"));
  await expect(session(page)).toContainText("working");
  const summary = terminal(page).locator("summary");
  await summary.focus();
  await page.keyboard.press("Shift+Tab");
  await expect(session(page)).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(summary).toBeFocused();
  // A live region around it would read out every change.
  await expect(page.locator("[aria-live] #screen, [role=status] #screen")).toHaveCount(0);
  await expect(session(page)).not.toHaveAttribute("aria-live", /./);
});

// One test for each view and size: a check of the whole page takes long, and
// all of them in one test took more than its time on a busy computer.
const wide = live("\x1b[32mworking\x1b[39m " + "x".repeat(180));
const VIEWS = [
  { name: "a live session", view: wide, says: "Watching." },
  { name: "a stopped relay", view: stopped, says: "Bees is not running." },
  { name: "a krun relay", view: krun, says: "Bees runs in a krun microVM" },
];
const SIZES = [
  { width: 1000, height: 700 },
  { width: 800, height: 600 },
  { width: 600, height: 400 },
];
for (const colorScheme of ["light", "dark"] as const)
  for (const { name, view, says } of VIEWS)
    for (const size of SIZES)
      test(`${name} fits ${size.width} x ${size.height} and is accessible, ${colorScheme}`, async ({
        page,
      }) => {
        await page.emulateMedia({ colorScheme });
        await page.setViewportSize(size);
        await open(page, wide);
        await next(page, view);
        await expect(seen(page)).toContainText(says);
        for (const opened of [false, true]) {
          await terminal(page).evaluate((el: HTMLDetailsElement, opened) => {
            el.open = opened;
          }, opened);
          // The page itself never scrolls: the screen and the commands do.
          const over = await page.evaluate(() => {
            const page = document.documentElement;
            return [page.scrollWidth - page.clientWidth, page.scrollHeight - page.clientHeight];
          });
          expect(over).toEqual([0, 0]);
          await page.clock.resume();
          const { violations } = await new AxeBuilder({ page }).analyze();
          expect(violations.map((violation) => violation.id)).toEqual([]);
        }
      });

// ---------- The buttons that open it ----------

const relay = { hive_name: "Bees", status: "working", isolation: "podman", version: "6.0.0" };
const state = {
  mode: "Working",
  reason: null,
  hive: { hub_url: "https://bees.example", hive_name: "Bees" },
  relay,
  task: null,
  quota: null,
  relays: [
    { name: "Bees", mode: "Working", relay, task: null, reason: null, quota: null },
    { name: "docs", mode: "Idle", relay, task: null, reason: null, quota: null },
  ],
};

const openMain = async (page: Page, path: string, state: object, failure: string | null = null) => {
  await page.addInitScript(
    ({ state, failure }) => {
      const opened: unknown[] = [];
      let hear: (event: { payload: unknown }) => void = () => {};
      Object.assign(window, {
        opened,
        send: (payload: unknown) => hear({ payload }),
        __TAURI__: {
          core: {
            async invoke(command: string, args?: { relay?: string }) {
              if (command === "get_state") return state;
              if (command === "joined_hives") return [{ name: "Bees", relays: ["docs", "old"] }];
              if (command !== "open_session") throw "The test has no answer";
              if (failure) throw failure;
              opened.push(args?.relay ?? "the hive's own");
            },
          },
          event: {
            async listen(event: string, handler: typeof hear) {
              if (event === "forager://state") hear = handler;
              return () => {};
            },
          },
        },
      });
    },
    { state, failure },
  );
  await page.goto(path);
};
const opened = (page: Page) =>
  page.evaluate(() => (window as unknown as { opened: string[] }).opened);

// With more than one relay, each has its own page there.
const ownPage = "/simple-view#relay=Bees";

test("Open session on the Status page opens the session of the relay shown", async ({ page }) => {
  await openMain(page, ownPage, state);
  const button = page.getByRole("button", { name: "Open session" });
  await expect(button).toHaveAccessibleDescription(
    "See live what the AI does. Watching changes nothing.",
  );
  await button.click();
  await expect.poll(() => opened(page)).toEqual(["Bees"]);
  await page.locator(".nav-relays").getByRole("link", { name: "docs", exact: true }).click();
  await button.click();
  await expect.poll(() => opened(page)).toEqual(["Bees", "docs"]);
});

test("Open session needs a running relay, and says so", async ({ page }) => {
  await openMain(page, ownPage, state);
  const button = page.getByRole("button", { name: "Open session" });
  await expect(button).toBeEnabled();
  await button.focus();
  await page.evaluate(
    (state) => (window as unknown as { send(state: unknown): void }).send(state),
    { ...state, mode: "Idle", relay: { ...relay, status: "stopped" } },
  );
  await expect(button).toBeDisabled();
  await expect(button).toHaveAccessibleDescription("You can open it while the relay runs.");
  // As for the other controls, the focus is not lost: it goes to Start.
  await expect(page.getByRole("button", { name: "Start contributing" })).toBeFocused();
});

test("a session that cannot be opened is said on the page", async ({ page }) => {
  await openMain(page, ownPage, state, "Bees is not running.");
  await page.getByRole("button", { name: "Open session" }).click();
  await expect(page.locator("#error")).toHaveText(
    "Forager could not open the session: Bees is not running.",
  );
});

test("each running relay on the Your relays page has its own Open session", async ({ page }) => {
  await openMain(page, "/relays", state);
  const row = (name: string) => page.locator(`#relays li[data-relay="${name}"]`);
  await expect(row("old")).toBeVisible();
  await expect(row("old").getByRole("button", { name: "Open session" })).toHaveCount(0);
  await row("docs").getByRole("button", { name: "Open session: docs" }).click();
  await expect.poll(() => opened(page)).toEqual(["docs"]);
});
