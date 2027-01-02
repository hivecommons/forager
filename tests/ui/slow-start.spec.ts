import { expect, test } from "./scripted-service.ts";
import type { Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

// What the pages show while a relay start takes long, because the relay's
// container image is downloaded first.

const NOW = 1_800_000_000;

const idle = {
  mode: "Idle",
  reason: null,
  relay: null,
  task: null,
  quota: null,
  quota_reserve_percent: 20,
  relay_model: { model: "claude-opus-5-5", effort: "high" },
  setup: { consent: "Ok" },
  hive: { hub_url: "https://hub.example", hive_name: "bees" },
  relays: [],
};
const downloading = {
  ...idle,
  starting: { relay: "bees", downloading: true, since: NOW - 185 },
};
const slow = { ...idle, starting: { ...downloading.starting, downloading: false } };
const named = { ...idle, starting: { ...downloading.starting, relay: "docs" } };

const TITLE = "Downloading what the relay needs";
const DETAIL =
  "Each task runs in a container, and its files are being downloaded. The first time that is about 2 GB, which can take many minutes. Later starts only download what changed.";

// The page with a scripted service in `state`. A start has no answer until
// `answerStart` refuses it. Calls are kept in `window.calls`.
const open = async (page: Page, url: string, state: object) => {
  await page.clock.install({ time: NOW * 1000 });
  await page.addInitScript((state) => {
    let current: unknown = state;
    const calls: [string, unknown][] = [];
    const handlers: ((event: { payload: unknown }) => void)[] = [];
    Object.assign(window, {
      calls,
      sendState(next: unknown) {
        current = next;
        for (const handler of handlers) handler({ payload: next });
      },
      answerStart: () => {},
      foragerTest: {
        core: {
          async invoke(command: string, args?: unknown) {
            calls.push([command, args]);
            switch (command) {
              case "get_state":
              case "quit":
              case "set_relay_model":
              case "set_role":
                return current;
              case "start_contributing":
                return new Promise((_, refuse) => Object.assign(window, { answerStart: refuse }));
              case "default_hub":
                return "https://hub.example";
              case "list_hub_hives":
                return [];
              case "joined_hives":
                return [{ name: "bees", hub: "", active: true, disabled: false, relays: ["docs"] }];
              case "offered_models":
                return { models: ["claude-opus-5-5"], all_answered: true };
              case "check_hive_rules":
                return {
                  can_start: true,
                  accepted_models: [],
                  accepted_backends: ["claude"],
                  min_effort: null,
                  why: null,
                };
              default:
                throw new Error(`The test has no answer for ${command}`);
            }
          },
        },
        event: {
          async listen(event: string, handler: (event: { payload: unknown }) => void) {
            if (event === "forager://state") handlers.push(handler);
            return () => {};
          },
        },
      },
    });
  }, state);
  await page.goto(url);
  await expect(page.locator("#sidebar-state")).not.toHaveText("Connecting…");
};

const sendState = (page: Page, state: object) =>
  page.evaluate((s) => (window as unknown as { sendState(s: unknown): void }).sendState(s), state);

const card = (page: Page, title = TITLE) => page.getByRole("region", { name: title });
const cancel = (page: Page) => page.getByRole("button", { name: "Cancel", exact: true });

for (const [name, url] of [
  ["Status", "/simple-view"],
  ["Choose a hive", "/choose-hive"],
  ["Your relays", "/relays"],
] as const) {
  test(`${name} says that the relay is being downloaded, and Cancel stops it`, async ({ page }) => {
    await page.setViewportSize({ width: 800, height: 600 });
    await open(page, url, idle);
    await expect(page.getByRole("heading", { name: /^Downloading/ })).toHaveCount(0);

    await sendState(page, downloading);
    await expect(card(page)).toContainText(DETAIL);
    await expect(card(page)).toContainText("Time so far: 3 min. How much is left is not known.");
    // No invented progress.
    await expect(card(page)).not.toContainText("%");
    await expect(page.locator("#sidebar-state")).toHaveText("Downloading…");
    await expect(page.locator("#sidebar-status")).toHaveAttribute("data-kind", "working");

    await cancel(page).click();
    const calls = await page.evaluate(() => (window as unknown as { calls: unknown[] }).calls);
    expect(calls).toContainEqual(["quit", { finishFirst: false, relay: "bees" }]);

    await cancel(page).focus();
    await sendState(page, idle);
    await expect(card(page)).toHaveCount(0);
    await expect(page.locator("#sidebar-state")).toHaveText("Idle");
    await expect(page.locator("body")).not.toBeFocused();
  });
}

test("a download is announced once, not each time the clock moves", async ({ page }) => {
  await open(page, "/simple-view", idle);
  await sendState(page, downloading);
  const said = page.locator('[aria-live="polite"]').filter({ hasText: TITLE });
  await expect(said).toHaveText(`${TITLE}. ${DETAIL}`);
  await said.evaluate((el) => {
    const changes = new MutationObserver(() => el.setAttribute("data-said-again", ""));
    changes.observe(el, { childList: true, characterData: true, subtree: true });
  });

  await page.clock.runFor(60_000);
  await sendState(page, downloading);
  await expect(card(page)).toContainText("Time so far: 4 min.");
  await expect(said).not.toHaveAttribute("data-said-again");

  await sendState(page, slow);
  await expect(card(page, "Starting the relay")).toContainText(
    "The relay is still starting. This can take a minute or more.",
  );
  await expect(card(page, "Starting the relay")).not.toContainText("How much is left");
});

// `done` of the 2.1 GB of the relay's container image.
const pulled = (done: number, total = 2_128_429_167) => ({
  ...idle,
  starting: { ...downloading.starting, pull: { done, total } },
});

test("a bar shows how much is downloaded, once hivectl says it", async ({ page }) => {
  await open(page, "/simple-view", downloading);
  const bar = card(page).getByRole("progressbar", { name: "Downloaded" });
  await expect(bar).toHaveCount(0);

  await sendState(page, pulled(900_000_000));
  await expect(bar).toBeVisible();
  expect(await bar.evaluate((el) => (el as HTMLProgressElement).position)).toBeCloseTo(0.42, 2);
  await expect(card(page)).toContainText("0.9 of 2.1 GB");
  await expect(card(page)).toContainText("42%");
  await expect(card(page)).toContainText(DETAIL);
  await expect(card(page)).toContainText("Time so far: 3 min.");
  await expect(card(page)).not.toContainText("How much is left");

  // Never all of it too early.
  await sendState(page, pulled(2_128_000_000));
  await expect(card(page)).toContainText("99%");
  await sendState(page, pulled(40_900_000, 311_000_000));
  await expect(card(page)).toContainText("40 of 311 MB");

  await sendState(page, slow);
  await expect(card(page, "Starting the relay")).toBeVisible();
  await expect(page.getByRole("progressbar")).toHaveCount(0);
});

test("a download that is complete says that it is being unpacked", async ({ page }) => {
  await open(page, "/simple-view", pulled(900_000_000));
  await sendState(page, pulled(2_128_429_167));
  await expect(card(page)).toContainText("2.1 of 2.1 GB");
  await expect(card(page)).toContainText("100%");
  await expect(card(page)).toContainText(
    "Everything is downloaded. It is now being unpacked, which can take a minute.",
  );
  await expect(card(page)).not.toContainText(DETAIL);
});

for (const scheme of ["light", "dark"] as const) {
  test(`the bar fits a small window and is accessible, ${scheme}`, async ({ page }) => {
    await page.emulateMedia({ colorScheme: scheme });
    await page.setViewportSize({ width: 600, height: 500 });
    await open(page, "/simple-view", pulled(900_000_000));
    const bar = card(page).getByRole("progressbar");
    await expect(bar).toBeVisible();
    expect((await bar.boundingBox())!.width).toBeGreaterThan(200);
    const { violations } = await new AxeBuilder({ page }).analyze();
    expect(violations.map((v) => v.id)).toEqual([]);
  });
}

test("the Status page shows the download in place of the idle banner", async ({ page }) => {
  await open(page, "/simple-view", downloading);
  await expect(card(page)).toBeVisible();
  await expect(page.locator("#state")).toBeHidden();

  // Another relay's download says nothing about the hive's own.
  await sendState(page, named);
  await expect(card(page, "Downloading what the relay docs needs")).toBeVisible();
  // The hive has a relay beside its own, so the cards are the page: the hive's
  // own relay's card says it does not run, and the card of docs that it starts.
  const cardOf = (name: string) => page.locator(`#relay-rows li[data-relay="${name}"]`);
  await expect(cardOf("bees").locator(".relay-card-state")).toHaveText("Not running");
  await expect(cardOf("docs").locator(".relay-card-state")).toHaveText("Starting…");
  // The foot of the sidebar is about all relays, and names the one that starts.
  await expect(page.locator("#sidebar-state")).toHaveText("Downloading…");
  await expect(page.locator("#sidebar-hive")).toHaveText("docs");
});

test("the card names a copy as the pages do", async ({ page }) => {
  await open(page, "/relays", { ...idle, starting: { ...downloading.starting, relay: "docs.2" } });
  await expect(card(page, "Downloading what the relay docs 2 needs")).toBeVisible();
});

test("a relay that is being downloaded cannot be started or removed", async ({ page }) => {
  await open(page, "/relays", named);
  const row = page.locator('#relays li[data-relay="docs"]');
  await expect(row).toContainText("Starting");
  // Its Start waits, and it has no Remove.
  await expect(row.getByRole("button")).toHaveText(["Start"]);
  await expect(row.getByRole("button", { name: "Start: docs" })).toHaveAttribute(
    "aria-disabled",
    "true",
  );
});

test("a cancelled start is no failure", async ({ page }) => {
  await open(page, "/choose-hive", idle);
  const start = page.getByRole("button", { name: "Start", exact: true });
  await start.click();
  await expect(page.locator("#status")).toHaveText("Starting…");
  await sendState(page, downloading);
  await expect(card(page)).toBeVisible();
  // The card says it already.
  await expect(page.locator("#status")).toHaveText("");
  await expect(start).toBeDisabled();

  await sendState(page, idle);
  await page.evaluate(() =>
    (window as unknown as { answerStart(e: string): void }).answerStart(
      "The start was cancelled. (START_CANCELLED)",
    ),
  );
  await expect(page.locator("#status")).toHaveText("The start was cancelled.");
  await expect(start).toBeEnabled();
});

// Lending a restart paused: the Status page offers "Start again", which
// sends Start.
const pausedAfterRestart = {
  ...idle,
  mode: "NeedsAttention",
  reason: { LendingPausedAfterRestart: { action: "Choose Start again on the Status page" } },
};

test("a cancelled start is no failure on the Status page", async ({ page }) => {
  await open(page, "/simple-view", pausedAfterRestart);
  await page.getByRole("link", { name: "Start again" }).click();

  await page.evaluate(() =>
    (window as unknown as { answerStart(e: string): void }).answerStart(
      "The start was cancelled. (START_CANCELLED)",
    ),
  );
  // The line that announces a change says it; the red alert stays empty.
  await expect(page.locator("#announce")).toHaveText("The start was cancelled.");
  await expect(page.locator("#error")).toHaveText("");
});

test("a cancelled start of a named relay is no failure on Your relays", async ({ page }) => {
  await open(page, "/relays", idle);
  const row = page.locator('#relays li[data-relay="docs"]');
  await row.getByRole("button", { name: "Start: docs" }).click();
  await expect(page.locator("#status")).toHaveText("Starting docs…");

  await page.evaluate(() =>
    (window as unknown as { answerStart(e: string): void }).answerStart(
      "The start was cancelled. (START_CANCELLED)",
    ),
  );
  // The news line says it; the red alert stays empty.
  await expect(page.locator("#status")).toHaveText("The start was cancelled.");
  await expect(page.locator("#error")).toHaveText("");
});

// The state that shows the end of the start comes before the answer to Cancel.
for (const [name, url] of [
  ["Status", "/simple-view"],
  ["Your relays", "/relays"],
] as const) {
  test(`${name} says that a cancelled relay did not stop, and the next card does not`, async ({
    page,
  }) => {
    await open(page, url, named);
    await page.evaluate(() => {
      const { core } = (window as unknown as { foragerTest: { core: Record<string, unknown> } })
        .foragerTest;
      const invoke = core.invoke as (command: string, args?: unknown) => unknown;
      core.invoke = (command: string, args?: unknown) =>
        command === "quit"
          ? new Promise((_, refuse) => Object.assign(window, { refuseQuit: refuse }))
          : invoke(command, args);
    });
    await cancel(page).click();
    await sendState(page, {
      ...idle,
      relays: [
        {
          name: "docs",
          mode: "NeedsAttention",
          reason: { RelayStopFailed: { action: "Choose Stop to try again" } },
          relay: { hive_name: "bees", status: "starting", isolation: "", version: "" },
          task: null,
          quota: null,
        },
      ],
    });
    await page.evaluate(() =>
      (window as unknown as { refuseQuit(e: string): void }).refuseQuit(
        "The relay docs could not be stopped. (RELAY_STOP_FAILED)",
      ),
    );
    await expect(page.locator("main")).toContainText("could not be stopped");

    await sendState(page, named);
    await expect(cancel(page)).toBeVisible();
    await expect(page.locator("#slow-start")).not.toContainText("Could not cancel");
  });
}

test("the ring stands still when the desktop asks for less motion", async ({ page }) => {
  await open(page, "/simple-view", downloading);
  await expect(card(page)).toBeVisible();
  const animation = () =>
    card(page)
      .locator(".status-banner-icon > *")
      .evaluate((el) => getComputedStyle(el).animationName);
  expect(await animation()).not.toBe("none");
  await page.emulateMedia({ reducedMotion: "reduce" });
  expect(await animation()).toBe("none");
});

for (const scheme of ["light", "dark"] as const) {
  for (const url of ["/simple-view", "/choose-hive", "/relays"]) {
    test(`the download fits ${url} and is accessible, ${scheme}`, async ({ page }) => {
      await page.emulateMedia({ colorScheme: scheme });
      await page.setViewportSize({ width: 600, height: 500 });
      await open(page, url, downloading);
      await expect(card(page)).toBeVisible();
      const wide = await page.evaluate(() => {
        const main = document.querySelector("main") as HTMLElement;
        return main.scrollWidth > main.clientWidth;
      });
      expect(wide).toBe(false);
      const { violations } = await new AxeBuilder({ page }).analyze();
      expect(violations.map((v) => v.id)).toEqual([]);
    });
  }
}
