import { expect, test } from "./scripted-service.ts";
import type { Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

// "Start contributing" on the Status page: it stands in Pause's place while
// the hive's own relay does not run, and starts that relay.

type Scripted = {
  calls: [string, unknown][];
  sendState(next: object): void;
  dropConnection(): void;
  // Answers the start under way: with a state, or refused with an error.
  answerStart(answer: object | string): void;
};

const noWork = { NoWork: { action: "Wait for work to become available" } };
const relay = { hive_name: "bees", status: "working", isolation: "podman", version: "6.0.0" };
const task = {
  repository: "example-org/example-repo",
  issue_or_pr: "#123",
  elapsed_seconds: 60,
  progress: null,
};

// Nothing was started since the service came up.
const neverStarted = {
  mode: "Idle",
  reason: null,
  relay: null,
  task: null,
  quota: null,
  relay_model: { model: "claude-opus-5-5", effort: "high" },
  setup: { consent: "Ok" },
  hive: { hub_url: "https://hub.example", hive_name: "bees" },
  relays: [],
  after_task: null,
  starting: null,
};
const stopped = { ...neverStarted, reason: noWork, relay: { ...relay, status: "stopped" } };
const working = { ...neverStarted, mode: "Working", relay, task };
const downloading = {
  ...stopped,
  starting: { relay: "bees", downloading: true, since: 1_800_000_000 },
};
const docs = { name: "docs", mode: "Working", relay, task, reason: null, quota: null };
const attention = (reason: object, more: object = {}) => ({
  ...stopped,
  mode: "NeedsAttention",
  reason,
  ...more,
});
const startFailed = attention({
  RelayStartFailed: { action: "Error: could not find a container runtime" },
});

// The page with a scripted service in `state`. A start has no answer until
// `answerStart` gives it one. Calls are kept in `window.calls`.
const open = async (page: Page, state: object) => {
  await page.addInitScript((state) => {
    let current: unknown = state;
    const calls: [string, unknown][] = [];
    const handlers = new Map<string, (event: { payload: unknown }) => void>();
    let settle = (_: object | string) => {};
    const sendState = (next: object) => {
      current = next;
      handlers.get("forager://state")?.({ payload: next });
    };
    Object.assign(window, {
      calls,
      sendState,
      dropConnection: () => handlers.get("forager://disconnected")?.({ payload: null }),
      answerStart: (answer: object | string) => settle(answer),
      foragerTest: {
        core: {
          async invoke(command: string, args?: unknown) {
            calls.push([command, args]);
            switch (command) {
              case "get_state":
              case "quit":
                return current;
              case "start_contributing":
                return new Promise((answer, refuse) => {
                  settle = (given) => {
                    if (typeof given === "string") return refuse(given);
                    // The service tells every window before it answers.
                    sendState(given);
                    answer(given);
                  };
                });
              default:
                throw new Error(`The test has no answer for ${command}`);
            }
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
  await page.goto("/simple-view");
  await expect(page.locator("#sidebar-state")).not.toHaveText("Connecting…");
};

const sendState = (page: Page, state: object) =>
  page.evaluate((state) => (window as unknown as Scripted).sendState(state), state);
const answerStart = (page: Page, answer: object | string) =>
  page.evaluate((answer) => (window as unknown as Scripted).answerStart(answer), answer);
const calls = (page: Page, command: string) =>
  page.evaluate(
    (command) => (window as unknown as Scripted).calls.filter(([name]) => name === command),
    command,
  );

const banner = (page: Page) => page.locator("#state");
const start = (page: Page) => page.getByRole("button", { name: "Start contributing" });
const pressStart = async (page: Page) => {
  await expect(start(page)).toBeVisible();
  await start(page).focus();
  await page.keyboard.press("Enter");
};
const pause = (page: Page) => page.getByRole("button", { name: "Pause", exact: true });
const why = (page: Page) => page.locator("#why");
const error = (page: Page) => page.locator("#error");
const announced = (page: Page) => page.locator("#announce");
// The heading, the foot of the sidebar and the title say the same. The ring
// turns only while a start pressed here has no answer.
const says = async (page: Page, words: string, busy = false) => {
  await expect(page.locator("#state-label")).toHaveText(words);
  await expect(page.locator("#sidebar-state")).toHaveText(words);
  await expect(page).toHaveTitle(`Forager — ${words}`);
  await expect(banner(page).locator(".busy-ring")).toBeVisible({ visible: busy });
  await expect(banner(page).locator("svg")).toBeVisible({ visible: !busy });
};
// What the line for screen readers says from now on, each time it changes.
const listenToAnnounced = (page: Page) =>
  page.evaluate(() => {
    const heard: string[] = [];
    Object.assign(window, { heard });
    const line = document.getElementById("announce") as HTMLElement;
    new MutationObserver(() => heard.push(line.textContent ?? "")).observe(line, {
      childList: true,
      characterData: true,
      subtree: true,
    });
  });
const heard = (page: Page) => page.evaluate(() => (window as unknown as { heard: string[] }).heard);
const STARTING = "Starting the relay. This can take a minute.";
const cardTitle = (page: Page) => page.getByRole("heading", { name: /^Downloading/ });

for (const [name, state, sentence] of [
  [
    "after Stop contributing",
    stopped,
    "Not contributing; the relay is stopped. To contribute again, choose Start contributing.",
  ],
  [
    "when nothing was started yet",
    neverStarted,
    "Not contributing. To contribute, choose Start contributing.",
  ],
] as const) {
  test(`${name}, one press of Start contributing starts the relay once`, async ({ page }) => {
    await open(page, state);
    await expect(start(page)).toBeVisible();
    await expect(pause(page)).toBeHidden();
    await expect(why(page)).toHaveText(sentence);
    await expect(page.getByRole("switch", { name: "No new tasks" })).toBeDisabled();
    await expect(page.getByRole("button", { name: "Stop contributing" })).toBeDisabled();

    await says(page, "Idle");
    await listenToAnnounced(page);
    await start(page).focus();
    for (let i = 0; i < 3; i++) await page.keyboard.press("Enter");
    await says(page, "Starting…", true);
    await expect(page.locator("#sidebar-status")).toHaveAttribute("data-kind", "working");
    await expect(start(page)).toBeDisabled();
    await expect(start(page)).toBeFocused();
    await expect(why(page)).toHaveText(STARTING);
    // The setup checks that a start runs send the state again.
    await sendState(page, state);
    await expect(start(page)).toBeDisabled();
    await says(page, "Starting…", true);
    expect(await heard(page)).toEqual([STARTING]);
    // No relay is named: it is the hive's own.
    expect(await calls(page, "start_contributing")).toEqual([["start_contributing", undefined]]);

    await answerStart(page, working);
    await says(page, "Working");
    expect(await heard(page)).toEqual([
      STARTING,
      "Forager: Working. example-org/example-repo #123.",
    ]);
    await expect(start(page)).toBeHidden();
    await expect(pause(page)).toBeEnabled();
    await expect(pause(page)).toBeFocused();
    await expect(page.getByRole("button", { name: "Stop contributing" })).toBeEnabled();
  });
}

test("without a saved model the relay can be started too", async ({ page }) => {
  await open(page, { ...stopped, relay_model: null });
  await pressStart(page);
  expect(await calls(page, "start_contributing")).toHaveLength(1);
});

test("without a hive the button is a link to choose one", async ({ page }) => {
  await open(page, { ...neverStarted, hive: null, relay_model: null });
  const link = banner(page).getByRole("link", { name: "Choose a hive" });
  await expect(link).toHaveAttribute("href", "choose-hive.html");
  await expect(start(page)).toBeHidden();
  await expect(pause(page)).toBeHidden();
  await expect(why(page)).toHaveText("Not contributing. To contribute, choose a hive.");

  // A hive joined in another window: the focus moves to what takes its place.
  await link.focus();
  await sendState(page, neverStarted);
  await expect(link).toBeHidden();
  await expect(start(page)).toBeFocused();
});

test("a start that fails says why, and can be tried again", async ({ page }) => {
  await open(page, stopped);
  await pressStart(page);
  await answerStart(page, "Claude Code sign-in: Sign in again. (SETUP_INCOMPLETE)");
  await expect(error(page)).toHaveText(/^Could not start: Claude Code sign-in: Sign in again\./);
  await says(page, "Idle");
  await expect(start(page)).toBeEnabled();
  await expect(start(page)).toBeFocused();

  // A reason in the state is said in the banner, and not again under it.
  const reason = "The relay could not be started. Error: could not find a container runtime.";
  for (let i = 0; i < 2; i++) {
    await page.keyboard.press("Enter");
    await expect(error(page)).toHaveText("");
    await expect(why(page)).toHaveText(STARTING);
    // Also after an earlier failure.
    await says(page, "Starting…", true);
    await sendState(page, startFailed);
    await answerStart(page, "The relay could not be started");
    await expect(why(page)).toHaveText(reason);
    await says(page, "Needs attention");
    // The same failure is said again to a screen reader.
    await expect(announced(page)).toHaveText(`Forager: Needs attention. ${reason}`);
    await expect(error(page)).toHaveText("");
    await expect(start(page)).toBeEnabled();
    await expect(start(page)).toBeFocused();
  }
  expect(await calls(page, "start_contributing")).toHaveLength(3);
});

test("Start again says that the relay is starting too, and starts it once", async ({ page }) => {
  const lending = {
    LendingPausedAfterRestart: { action: "Choose Start again on the Status page" },
  };
  await open(page, attention(lending, { relay: null }));
  const resume = page.getByRole("link", { name: "Start again" });
  await resume.focus();
  for (let i = 0; i < 3; i++) await page.keyboard.press("Enter");
  await says(page, "Starting…", true);
  await expect(why(page)).toHaveText(STARTING);
  await expect(resume).toHaveAttribute("aria-disabled", "true");
  await expect(resume).toBeFocused();
  expect(await calls(page, "start_contributing")).toHaveLength(1);
  await answerStart(page, working);
  await says(page, "Working");
  await expect(pause(page)).toBeFocused();
});

test("a slow start shows its card, which keeps the focus, and Cancel brings the button back", async ({
  page,
}) => {
  await open(page, stopped);
  await pressStart(page);
  await sendState(page, downloading);
  await expect(cardTitle(page)).toBeVisible();
  await expect(banner(page)).toBeHidden();
  // The service's own words for its slow start.
  await expect(page.locator("#sidebar-state")).toHaveText("Downloading…");
  await expect(page).toHaveTitle("Forager — Downloading…");
  // Not on Cancel: Enter pressed once more must not cancel the start.
  await expect(cardTitle(page)).toBeFocused();
  await page.keyboard.press("Enter");
  expect(await calls(page, "quit")).toEqual([]);

  await page.keyboard.press("Tab");
  await expect(page.getByRole("button", { name: "Cancel", exact: true })).toBeFocused();
  await page.keyboard.press("Enter");
  expect(await calls(page, "quit")).toEqual([["quit", { finishFirst: false, relay: "bees" }]]);
  await sendState(page, stopped);
  await answerStart(page, "The start was cancelled. (START_CANCELLED)");
  await expect(cardTitle(page)).toHaveCount(0);
  await expect(announced(page)).toHaveText("The start was cancelled.");
  await expect(error(page)).toHaveText("");
  await expect(start(page)).toBeEnabled();
  await expect(start(page)).toBeFocused();

  // The next one succeeds.
  await page.keyboard.press("Enter");
  await sendState(page, downloading);
  await expect(cardTitle(page)).toBeFocused();
  await answerStart(page, working);
  await expect(pause(page)).toBeFocused();
});

test("there is one primary action: a state's own comes before Start contributing", async ({
  page,
}) => {
  await open(page, stopped);
  const primary = page.locator(".btn-primary:visible");
  const shows = async (state: object, action: string) => {
    await sendState(page, state);
    await expect(primary).toHaveText([action]);
  };
  await shows(attention({ ConsentNeeded: { action: "Review it" } }), "Review consent");
  await shows(attention({ SetupIncomplete: { action: "See it" } }), "Open setup checklist");
  const login = { LoginExpired: { which: "github", action: "Sign in" } };
  await shows(attention(login), "Open setup checklist");
  const resume = { LendingPausedAfterRestart: { action: "Choose Start again on the Status page" } };
  await shows(attention(resume, { relay: null }), "Start again");
  // Relays that finish their task first: named ones, beside the stopped own.
  const finishing = { ...docs, mode: "Draining" };
  for (const after_task of ["Stop", "Quit"])
    await shows({ ...stopped, relays: [finishing], after_task }, "Keep contributing");

  // These have no action of their own.
  await shows(attention({ RelayStopped: { action: "Click Start" } }), "Start contributing");
  await shows(startFailed, "Start contributing");
  await shows(
    { ...stopped, reason: { HandedBack: { action: "Click Start to take a new task" } } },
    "Start contributing",
  );

  // While a relay runs, Pause is there as before.
  await sendState(page, { ...working, mode: "Idle", task: null, reason: noWork });
  await expect(primary).toHaveCount(0);
  await expect(pause(page)).toBeEnabled();
  await sendState(page, { ...attention({ RelayStatusUnreadable: { action: "Wait" } }), relay });
  await expect(primary).toHaveCount(0);
  await expect(pause(page)).toBeEnabled();
});

test("a start or a stop made elsewhere changes the button and keeps the focus", async ({
  page,
}) => {
  await open(page, working);
  await pause(page).focus();
  await sendState(page, stopped);
  await expect(start(page)).toBeFocused();

  // Started from the Hives page of another window: slow, and then running.
  await sendState(page, downloading);
  await expect(cardTitle(page)).toBeFocused();
  await sendState(page, working);
  await expect(pause(page)).toBeFocused();
  expect(await calls(page, "start_contributing")).toEqual([]);
});

test("named relays do not hide that the hive's own relay can be started", async ({ page }) => {
  await open(page, { ...neverStarted, relays: [docs] });
  const row = page.locator('#relay-rows li[data-relay="bees"]');
  await expect(row.getByRole("heading")).toHaveText("bees");
  await expect(row.locator(".relay-card-state")).toHaveText("Not running");
  await expect(row.getByRole("button", { name: "Start: bees" })).toBeEnabled();
  await row.getByRole("link", { name: "bees", exact: true }).click();
  await expect(start(page)).toBeEnabled();
  await expect(why(page)).toHaveText("Not contributing. To contribute, choose Start contributing.");

  // The service starts one relay at a time.
  await start(page).focus();
  await sendState(page, {
    ...stopped,
    relays: [docs],
    starting: { ...downloading.starting, relay: "other" },
  });
  await expect(start(page)).toBeDisabled();
  await expect(start(page)).toBeFocused();
  await page.keyboard.press("Enter");
  expect(await calls(page, "start_contributing")).toEqual([]);
  await sendState(page, { ...stopped, relays: [docs] });
  await expect(start(page)).toBeEnabled();
});

test("a connection lost during a start leaves no start button behind", async ({ page }) => {
  await open(page, stopped);
  await pressStart(page);
  await page.evaluate(() => (window as unknown as Scripted).dropConnection());
  await expect(page.locator("#state-label")).toHaveText("Not connected");
  await expect(start(page)).toBeHidden();
  await expect(page.getByRole("button", { name: "Restart service" })).toBeFocused();
  await says(page, "Not connected");

  await answerStart(page, "Forager's background service is not running");
  await sendState(page, stopped);
  await expect(start(page)).toBeEnabled();
});

// What leads from a stopped relay to each new button. One test for each: a
// check of the whole page takes long, and all of them in one test took more
// than its time on a busy computer.
const BUTTONS: Record<string, (page: Page) => Promise<void>> = {
  "Start contributing": async (page) => {
    await expect(start(page)).toBeEnabled();
  },
  "Start contributing, pressed": async (page) => {
    await start(page).click();
    await expect(start(page)).toBeDisabled();
    await expect(start(page)).toHaveCSS("cursor", "not-allowed");
  },
  "Start contributing after a failed start": async (page) => {
    await start(page).click();
    await expect(start(page)).toBeDisabled();
    await answerStart(page, startFailed);
    await expect(start(page)).toBeEnabled();
  },
  "Choose a hive": async (page) => {
    await sendState(page, { ...neverStarted, hive: null });
    await expect(banner(page).getByRole("link", { name: "Choose a hive" })).toBeVisible();
  },
};
for (const colorScheme of ["light", "dark"] as const) {
  for (const [name, show] of Object.entries(BUTTONS)) {
    test(`the page fits and is accessible with ${name}, ${colorScheme}`, async ({ page }) => {
      await page.emulateMedia({ colorScheme });
      await open(page, stopped);
      await show(page);
      for (const [width, height] of [
        [800, 600],
        [600, 500],
      ]) {
        await page.setViewportSize({ width, height });
        const main = page.locator("main");
        expect(await main.evaluate((el) => el.scrollWidth - el.clientWidth)).toBe(0);
        // "Recent work" is below the fold on purpose; the controls above it are not.
        if (width === 800) await expect(page.locator("#btn-stop")).toBeInViewport({ ratio: 1 });
        expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
      }
    });
  }
}

// Consent is given for a hive and an AI tool, so it is missing after a join and
// after a change of the tool in Preferences.
for (const [name, state, sentence] of [
  ["after a join", neverStarted, "Not contributing. To contribute, choose Review consent."],
  [
    "after a change of the AI tool",
    stopped,
    "Not contributing; the relay is stopped. To contribute again, choose Review consent.",
  ],
] as const) {
  test(`without consent, ${name}, the banner leads to the consent page`, async ({ page }) => {
    const missing = { consent: { Missing: { fix: "Review and confirm the consent statement" } } };
    await open(page, { ...state, setup: missing });
    await says(page, "Idle");
    await expect(why(page)).toHaveText(sentence);
    await expect(page.locator(".btn-primary:visible")).toHaveText(["Review consent"]);
    await expect(pause(page)).toBeHidden();
    await expect(start(page)).toBeHidden();

    // Consent given meanwhile brings Start contributing.
    await sendState(page, state);
    await expect(page.locator(".btn-primary:visible")).toHaveText(["Start contributing"]);
    await sendState(page, { ...state, setup: missing });

    await page.getByRole("link", { name: "Review consent" }).click();
    await expect(page).toHaveURL(/\/consent(\.html)?$/);
  });
}
