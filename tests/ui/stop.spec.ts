import { expect, test } from "@playwright/test";
import type { Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

// serve redirects the .html URL and drops its query string.
const simpleViewUrl = "/simple-view";

// The scripted service of simple-view.spec.ts, with a `quit` that answers the
// way the service does: finishing first with a task running drains, anything
// else stops the relay at once. `window.pushState` sends a `forager://state`
// event, and `window.refuseQuit` makes the next `quit` fail with that text.
test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    const noWork = { NoWork: { action: "Wait for work to become available" } };
    let state: Record<string, unknown> = {
      mode: "Working",
      reason: null,
      hive: { hub_url: "https://hub.example", hive_name: "example-hive" },
      relay: {
        hive_name: "example-hive",
        status: "working",
        isolation: "podman",
        version: "6.0.0",
      },
      task: {
        repository: "example-org/example-repo",
        issue_or_pr: "#123",
        elapsed_seconds: 1080,
        progress: "Running the tests",
      },
      quota: {
        tool: "Claude Code",
        percent_remaining: 62,
        reserve_percent: 20,
        window_reset_seconds: null,
      },
    };
    let refusal: string | null = null;
    const handlers = new Map<string, ((event: { payload: unknown }) => void)[]>();
    const emit = (name: string, payload: unknown) => {
      for (const handler of handlers.get(name) ?? []) handler({ payload });
    };
    const commands: string[] = [];
    Object.assign(window, {
      commands,
      pushState(next: Record<string, unknown>) {
        state = { ...state, ...next };
        emit("forager://state", state);
      },
      dropConnection() {
        emit("forager://disconnected", null);
      },
      refuseQuit(text: string) {
        refusal = text;
      },
      __TAURI__: {
        core: {
          async invoke(command: string, args?: { finishFirst?: boolean }) {
            // "Recent work" reads by itself, which is no answer to a press.
            if (command === "finished_tasks") throw new Error("Not running");
            commands.push(args === undefined ? command : `${command}:${JSON.stringify(args)}`);
            switch (command) {
              case "get_state":
                return state;
              case "quit":
                // Tauri rejects with the command's error string.
                if (refusal !== null) throw refusal;
                state =
                  args?.finishFirst && state.task
                    ? { ...state, mode: "Draining", reason: noWork }
                    : {
                        ...state,
                        mode: "Idle",
                        reason: noWork,
                        task: null,
                        relay: { ...(state.relay as object), status: "stopped" },
                      };
                return state;
              default:
                throw new Error(`Unexpected Tauri command: ${command}`);
            }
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
  });
  await page.goto(simpleViewUrl);
  await expect(page.locator("#state-label")).toHaveText("Working");
});

const push = (page: Page, next: Record<string, unknown>) =>
  page.evaluate((n) => (window as unknown as { pushState(n: unknown): void }).pushState(n), next);

const sent = (page: Page) =>
  page.evaluate(() => (window as unknown as { commands: string[] }).commands);

const stopButton = (page: Page) => page.getByRole("button", { name: "Stop contributing" });
const dialog = (page: Page) => page.getByRole("dialog", { name: "Stop contributing?" });
const choice = (page: Page, name: string) =>
  dialog(page).getByRole("button", { name, exact: true });

const taskNote = (page: Page) => dialog(page).getByText("A task is running.");

const finish = "Finish the current task, then stop";
const handBack = "Hand the task back and stop now";

// No task: the relay is ready and waits for one.
const idle = {
  mode: "Idle",
  task: null,
  reason: { NoWork: { action: "Wait for work to become available" } },
};

test("with a task running, Stop contributing asks whether to finish it or hand it back", async ({
  page,
}) => {
  await expect(stopButton(page)).toBeEnabled();
  await expect(dialog(page)).toBeHidden();
  await stopButton(page).click();

  await expect(dialog(page)).toBeVisible();
  await expect(dialog(page)).toContainText("This window stays open");
  await expect(taskNote(page)).toBeVisible();
  await expect(choice(page, finish)).toBeVisible();
  await expect(choice(page, handBack)).toBeVisible();
  await expect(choice(page, "Cancel")).toBeVisible();
  await expect(choice(page, "Stop")).toBeHidden();
  // Opening the dialog sends nothing.
  expect(await sent(page)).toEqual(["get_state"]);
});

test("finishing first sends quit with finishFirst true and shows the service's answer", async ({
  page,
}) => {
  await expect(stopButton(page)).toBeEnabled();
  await stopButton(page).click();
  await choice(page, finish).click();

  await expect(dialog(page)).toBeHidden();
  await expect(page.locator("#state-label")).toHaveText("Finishing the current task");
  expect(await sent(page)).toEqual(["get_state", 'quit:{"finishFirst":true}']);
});

test("handing the task back sends quit with finishFirst false and shows the service's answer", async ({
  page,
}) => {
  await expect(stopButton(page)).toBeEnabled();
  await stopButton(page).click();
  await choice(page, handBack).click();

  await expect(dialog(page)).toBeHidden();
  await expect(page.locator("#state-label")).toHaveText("Idle");
  await expect(page.locator('dd[data-field="task"]')).toHaveText("No task");
  expect(await sent(page)).toEqual(["get_state", 'quit:{"finishFirst":false}']);
});

test("with no task running, the dialog offers one Stop, which stops at once", async ({ page }) => {
  await expect(stopButton(page)).toBeEnabled();
  await push(page, idle);
  await expect(page.locator("#state-label")).toHaveText("Idle");
  await stopButton(page).click();

  await expect(dialog(page)).toBeVisible();
  await expect(taskNote(page)).toBeHidden();
  await expect(choice(page, finish)).toBeHidden();
  await expect(choice(page, handBack)).toBeHidden();
  await expect(choice(page, "Cancel")).toBeVisible();
  await choice(page, "Stop").click();

  await expect(dialog(page)).toBeHidden();
  expect(await sent(page)).toEqual(["get_state", 'quit:{"finishFirst":false}']);
});

test("the dialog follows a task that ends while it is open", async ({ page }) => {
  await expect(stopButton(page)).toBeEnabled();
  await stopButton(page).click();
  await expect(choice(page, handBack)).toBeVisible();
  await push(page, idle);

  await expect(choice(page, handBack)).toBeHidden();
  await expect(choice(page, finish)).toBeHidden();
  await expect(choice(page, "Stop")).toBeVisible();
});

test("Cancel and Escape close the dialog, send nothing and return to the button", async ({
  page,
}) => {
  await expect(stopButton(page)).toBeEnabled();
  await stopButton(page).focus();
  await page.keyboard.press("Enter");
  await expect(dialog(page)).toBeVisible();
  // The dialog opens on Cancel, so a second Enter does not quit.
  await expect(choice(page, "Cancel")).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(dialog(page)).toBeHidden();
  await expect(stopButton(page)).toBeFocused();

  await page.keyboard.press("Enter");
  await expect(dialog(page)).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(dialog(page)).toBeHidden();
  await expect(stopButton(page)).toBeFocused();

  await expect(page.locator("#state-label")).toHaveText("Working");
  expect(await sent(page)).toEqual(["get_state"]);
});

test("the open dialog keeps the keyboard inside it", async ({ page }) => {
  await expect(stopButton(page)).toBeEnabled();
  await stopButton(page).focus();
  await page.keyboard.press("Enter");
  await expect(choice(page, "Cancel")).toBeFocused();

  // Tab goes round the dialog's own buttons and never reaches the page behind.
  const focused: string[] = [];
  for (let i = 0; i < 6; i++) {
    await page.keyboard.press("Tab");
    focused.push(
      await page.evaluate(() => {
        const el = document.activeElement;
        if (!el || el === document.body) return "nothing";
        return el.closest("dialog") ? el.id : `outside the dialog: ${el.id || el.tagName}`;
      }),
    );
  }
  expect(focused.filter((where) => where.startsWith("outside"))).toEqual([]);
  expect(focused).toContain("stop-finish");
  expect(focused).toContain("stop-hand-back");
});

test("a quit the service refuses is reported and can be tried again", async ({ page }) => {
  await expect(stopButton(page)).toBeEnabled();
  await page.evaluate(() =>
    (window as unknown as { refuseQuit(text: string): void }).refuseQuit(
      "Forager is still starting the relay. Try again in a moment. (START_IN_PROGRESS)",
    ),
  );
  await stopButton(page).click();
  await choice(page, handBack).click();

  await expect(dialog(page)).toBeHidden();
  await expect(page.locator("#error")).toContainText("Forager is still starting the relay.");
  await expect(page.locator("#state-label")).toHaveText("Working");
  await expect(stopButton(page)).toBeEnabled();
});

test("Stop contributing is unavailable while the service is not connected", async ({ page }) => {
  await expect(stopButton(page)).toBeEnabled();
  await page.evaluate(() => (window as unknown as { dropConnection(): void }).dropConnection());
  await expect(page.locator("#state-label")).toHaveText("Not connected");
  await expect(stopButton(page)).toBeDisabled();

  // The next state from the service brings it back.
  await push(page, {});
  await expect(stopButton(page)).toBeEnabled();
});

test("the stop dialog has no accessibility violations, with and without a task", async ({
  page,
}) => {
  await expect(stopButton(page)).toBeEnabled();
  await stopButton(page).click();
  await expect(dialog(page)).toBeVisible();
  const withTask = await new AxeBuilder({ page }).analyze();
  expect(withTask.violations).toEqual([]);

  await push(page, idle);
  await expect(choice(page, "Stop")).toBeVisible();
  const withoutTask = await new AxeBuilder({ page }).analyze();
  expect(withoutTask.violations).toEqual([]);
});

test("after a quit the page says the relay is stopped and offers nothing that cannot work", async ({
  page,
}) => {
  await expect(stopButton(page)).toBeEnabled();
  await stopButton(page).click();
  await choice(page, handBack).click();
  await expect(dialog(page)).toBeHidden();
  await expect(page.locator('dd[data-field="task"]')).toHaveText("No task");

  // Soft checks, so one run shows every one that fails.
  const stopped =
    "Not contributing; the relay is stopped. To contribute again, choose Start contributing.";
  await expect.soft(page.locator("#why")).toHaveText(stopped);
  await expect.soft(page.getByRole("status")).toHaveText(`Forager: Idle. ${stopped}`);
  // Nothing runs, so there is nothing to pause, to finish or to quit.
  await expect.soft(page.getByRole("button", { name: "Pause" })).toBeHidden();
  await expect.soft(page.getByRole("switch", { name: "No new tasks" })).toBeDisabled();
  await expect.soft(stopButton(page)).toBeDisabled();
  // The way back to Start stays.
  await expect.soft(page.getByRole("link", { name: "Choose a hive" })).toBeVisible();
  await expect.soft(page.locator("#state-label")).toHaveText("Idle");
  await expect.soft(page).toHaveTitle("Forager — Idle");
});

test("a quit moves the keyboard focus to Start contributing, an ordinary update does not", async ({
  page,
}) => {
  await expect(stopButton(page)).toBeEnabled();
  // An ordinary update: the task ends and the relay waits for the next one.
  // Pause stays available, and the focus stays on it.
  const pause = page.getByRole("button", { name: "Pause" });
  await pause.focus();
  await push(page, idle);
  await expect(page.locator("#state-label")).toHaveText("Idle");
  await expect(pause).toBeEnabled();
  await expect(pause).toBeFocused();

  // Quit by keyboard. The dialog opens on Cancel; Stop is the button before it.
  await stopButton(page).focus();
  await page.keyboard.press("Enter");
  await expect(choice(page, "Cancel")).toBeFocused();
  await page.keyboard.press("Shift+Tab");
  await expect(choice(page, "Stop")).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(dialog(page)).toBeHidden();
  expect(await sent(page)).toEqual(["get_state", 'quit:{"finishFirst":false}']);

  // Closing the dialog returned the focus to "Stop contributing", which the quit
  // made unavailable. The focus is on the one thing left to do.
  await expect(page.getByRole("button", { name: "Start contributing" })).toBeFocused();
});
