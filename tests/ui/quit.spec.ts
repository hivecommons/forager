import { expect, test } from "./scripted-service.ts";
import type { Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";
import { keepsTheKeyboard } from "./dialog-keyboard";

// "Quit Forager" in the sidebar: it ends the whole app, unlike "Stop
// contributing" (stop.spec.ts). The question is on the Status page, wherever it
// was chosen. The app closes the window itself, so here a
// quit that works leaves the page as it is.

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
  progress: null,
};
const working = {
  mode: "Working",
  reason: null,
  hive: { hub_url: "https://hub.example", hive_name: "example-hive" },
  relay,
  task,
  quota: null,
};
const idle = { ...working, mode: "Idle", reason: noWork, task: null };
const stopped = { ...idle, relay: { ...relay, status: "stopped" } };
const waiting = { ...working, mode: "Draining", reason: noWork, after_task: "Quit" };
const blocked = { ...waiting, mode: "NeedsAttention", reason: null, task: null };

interface TestWindow {
  calls: string[];
  send(event: string, payload: unknown): void;
  answerQuit(state: unknown, error?: string): void;
}

// The page with a scripted app. `quit_forager` waits until `answerQuit` gives
// its answer: a state, or an error as the window process words it.
const open = async (page: Page, state: object | null, url = "/simple-view") => {
  await page.addInitScript((state) => {
    const calls: string[] = [];
    const handlers = new Map<string, (event: { payload: unknown }) => void>();
    let answer: ((state: unknown, error?: string) => void) | null = null;
    Object.assign(window, {
      calls,
      send: (event: string, payload: unknown) => handlers.get(event)?.({ payload }),
      answerQuit: (state: unknown, error?: string) => answer?.(state, error),
      foragerTest: {
        core: {
          invoke(command: string, args?: unknown) {
            // "Recent work" reads by itself, which is no answer to a press.
            // The page asks once what hivectl has saved for the hive.
            if (command === "joined_hives") return Promise.resolve([]);
            if (command !== "get_state" && command !== "finished_tasks")
              calls.push(`${command}:${JSON.stringify(args)}`);
            if (command === "get_state" && state !== null) return Promise.resolve(state);
            if (command !== "quit_forager") return Promise.reject("not running");
            return new Promise((resolve, reject) => {
              answer = (state, error) => (error === undefined ? resolve(state) : reject(error));
            });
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
  await page.goto(url);
};

const answerQuit = (page: Page, state: unknown, error?: string) =>
  page.evaluate(
    ([state, error]) =>
      (window as unknown as TestWindow).answerQuit(state, error as string | undefined),
    [state, error],
  );
const send = (page: Page, event: string, payload: unknown) =>
  page.evaluate(
    ([event, payload]) => (window as unknown as TestWindow).send(event as string, payload),
    [event, payload],
  );
const calls = (page: Page) => page.evaluate(() => (window as unknown as TestWindow).calls);

const label = (page: Page) => page.locator("#state-label");
const quitLink = (page: Page) => page.getByRole("link", { name: "Quit Forager", exact: true });
const dialog = (page: Page) => page.getByRole("dialog", { name: "Quit Forager?" });
const choices = (page: Page) => dialog(page).locator("button:visible");

const finish = "Finish the current task, then quit";
const handBack = "Hand the task back and quit now";
const refused = "The relay could not be stopped; it may still take work (RELAY_STOP_FAILED)";
const problem =
  'Forager has not quit: The relay could not be stopped; it may still take work. If you quit anyway, a relay may keep running without Forager and use your AI quota. "hivectl relay stop example-hive" in a terminal stops it.';

test("the page tells quitting, stopping and closing the tab apart", async ({ page }) => {
  await open(page, stopped);
  await expect(label(page)).toHaveText("Idle");
  // With no relay to stop there is still an app to quit.
  await expect(page.getByRole("button", { name: "Stop contributing" })).toBeDisabled();
  await expect(page.getByRole("button", { name: "Stop contributing" })).toHaveAccessibleDescription(
    "Stop the relay and take no more tasks. Forager stays open.",
  );
  await quitLink(page).focus();
  await page.keyboard.press("Enter");
  await expect(dialog(page)).toContainText(
    "the background service and the program behind this tab",
  );
  await expect(dialog(page)).toContainText("in the background, only close this tab instead");
  await expect(choices(page)).toHaveText(["Quit", "Cancel"]);
  await page.keyboard.press("Escape");
  await expect(dialog(page)).toBeHidden();
  await expect(quitLink(page)).toBeFocused();
  expect(await calls(page)).toEqual([]);
});

test("quitting says what it waits for, and cannot be chosen twice", async ({ page }) => {
  await open(page, idle);
  await expect(label(page)).toHaveText("Idle");
  await quitLink(page).click();
  await dialog(page).getByRole("button", { name: "Quit", exact: true }).click();

  await expect(dialog(page)).toContainText("Stopping the relay. This can take a minute.");
  for (const button of await choices(page).all()) await expect(button).toBeDisabled();
  await page.keyboard.press("Escape");
  await expect(dialog(page)).toBeVisible();
  expect(await calls(page)).toEqual(['quit_forager:{"finishFirst":false,"anyway":false}']);
});

test("with a task, Forager can finish it first, says so, and can be kept", async ({ page }) => {
  await open(page, working);
  await expect(label(page)).toHaveText("Working");
  await quitLink(page).click();
  await expect(choices(page)).toHaveText([finish, handBack, "Cancel"]);
  await dialog(page).getByRole("button", { name: finish }).click();
  await answerQuit(page, waiting);

  await expect(dialog(page)).toBeHidden();
  await expect(page.locator("#why")).toHaveText(
    "Forager quits when the current task is done. To go on instead, choose Keep contributing.",
  );
  await expect(page.getByRole("button", { name: "Keep contributing" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Stop contributing" })).toBeDisabled();
  // The dialog still offers not to wait.
  await quitLink(page).click();
  await expect(choices(page)).toHaveText([handBack, "Cancel"]);
  expect(await calls(page)).toEqual(['quit_forager:{"finishFirst":true,"anyway":false}']);
});

test("the open dialog keeps the keyboard inside it", async ({ page }) => {
  await open(page, working);
  await expect(label(page)).toHaveText("Working");
  await quitLink(page).focus();
  await page.keyboard.press("Enter");
  await expect(choices(page)).toHaveText([finish, handBack, "Cancel"]);
  await keepsTheKeyboard(page, dialog(page));
});

for (const colorScheme of ["light", "dark"] as const)
  test(`the open dialog has no accessibility violations, ${colorScheme}`, async ({ page }) => {
    await page.emulateMedia({ colorScheme });
    await open(page, working);
    await expect(label(page)).toHaveText("Working");
    await quitLink(page).click();
    await expect(dialog(page)).toBeVisible();
    expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
  });

test("a named relay's task is asked about too", async ({ page }) => {
  const row = { name: "docs", mode: "Working", relay, task, reason: null, quota: null };
  await open(page, { ...stopped, relays: [row] });
  await expect(label(page)).toHaveText("Idle");
  await quitLink(page).click();
  await expect(choices(page)).toHaveText([finish, handBack, "Cancel"]);
});

test("a relay that does not stop is reported, and quitting anyway is offered", async ({ page }) => {
  await page.setViewportSize({ width: 600, height: 500 });
  await open(page, working);
  await expect(label(page)).toHaveText("Working");
  await quitLink(page).click();
  await dialog(page).getByRole("button", { name: handBack }).click();
  await answerQuit(page, null, refused);

  await expect(dialog(page).getByRole("alert")).toHaveText(problem);
  await expect(choices(page)).toHaveText([finish, handBack, "Quit anyway", "Cancel"]);
  await expect(dialog(page).getByRole("button", { name: "Cancel" })).toBeFocused();
  expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
  // The whole dialog is on screen in the smallest window.
  const box = (await dialog(page).boundingBox())!;
  expect(box.y).toBeGreaterThanOrEqual(0);
  expect(box.y + box.height).toBeLessThanOrEqual(500);

  await dialog(page).getByRole("button", { name: "Quit anyway" }).click();
  expect((await calls(page)).at(-1)).toBe('quit_forager:{"finishFirst":false,"anyway":true}');
});

test("a quit that waited and cannot stop the relay says so until it can", async ({ page }) => {
  await open(page, blocked);
  await expect(label(page)).toHaveText("Needs attention");
  await expect(page.locator("#why")).toHaveText(
    "Forager cannot quit: a relay did not stop, so it may still take tasks. Forager tries again every 15 seconds. To go on instead, choose Keep contributing.",
  );
  await quitLink(page).click();
  await expect(dialog(page).getByRole("alert")).toContainText("a relay did not stop");
  await expect(choices(page)).toHaveText(["Quit", "Quit anyway", "Cancel"]);
});

test("Forager can be quit while its background service is not there", async ({ page }) => {
  await open(page, working);
  await expect(label(page)).toHaveText("Working");
  await send(page, "forager://disconnected", null);
  await expect(label(page)).toHaveText("Not connected");
  await quitLink(page).click();
  await expect(dialog(page).getByRole("alert")).toContainText(
    "it cannot reach its background service",
  );
  await expect(choices(page)).toHaveText(["Quit anyway", "Cancel"]);
});

test("the quit link opens the question, each time it is chosen", async ({ page }) => {
  await open(page, working, "/simple-view#quit");
  await expect(choices(page)).toHaveText([finish, handBack, "Cancel"]);
  await dialog(page).getByRole("button", { name: "Cancel" }).click();
  await expect(dialog(page)).toBeHidden();

  // The page is open already, and even asks something else.
  await page.getByRole("button", { name: "Stop contributing" }).click();
  await page.evaluate(() => (window.location.hash = "#quit"));
  await expect(dialog(page)).toBeVisible();
  await expect(page.getByRole("dialog", { name: "Stop contributing?" })).toBeHidden();
  expect(await calls(page)).toEqual([]);
});

test("every page with the sidebar ends it with Quit Forager, which leads to the question", async ({
  page,
}) => {
  await open(page, working);
  for (const url of [
    "/simple-view",
    "/activity",
    "/choose-hive",
    "/relays",
    "/preferences",
    "/help",
    "/feedback",
  ]) {
    await page.goto(url);
    await expect(page.locator(".sidebar .nav-item").last(), url).toHaveText("Quit Forager");
    await quitLink(page).click();
    await expect(choices(page), url).toHaveText([finish, handBack, "Cancel"]);

    // Cancel leaves the contributor on the Status page, which shows the task.
    await dialog(page).getByRole("button", { name: "Cancel" }).click();
    await expect(dialog(page)).toBeHidden();
    await expect(page.getByRole("heading", { level: 1 })).toHaveText("Status");
    await expect(label(page)).toHaveText("Working");
    await expect(page).not.toHaveURL(/#quit/);
  }
});

test("a role typed on Preferences is saved when Quit Forager is chosen", async ({ page }) => {
  await page.addInitScript(() =>
    window.addEventListener("pagehide", () =>
      sessionStorage.setItem("asked", (window as unknown as TestWindow).calls.join("\n")),
    ),
  );
  await open(page, working, "/preferences");
  await page.locator("#role").fill("reviewer");
  await quitLink(page).click();
  await expect(dialog(page)).toBeVisible();
  const asked = await page.evaluate(() => sessionStorage.getItem("asked"));
  expect(asked).toContain('set_relay_role:{"role":"reviewer"}');
});
