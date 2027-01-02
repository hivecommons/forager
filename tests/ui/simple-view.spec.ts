import { expect, test } from "./scripted-service.ts";
import type { Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

// serve redirects the .html URL and drops its query string.
const simpleViewUrl = "/simple-view";

// A scripted service: `get_state` answers with the state below, commands
// change it, and `window.pushState` sends a `forager://state` event.
test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    const failure = new URLSearchParams(window.location.search).get("failure");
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
      foragerTest: {
        core: {
          async invoke(command: string, args?: { enabled?: boolean }) {
            // "Recent work" reads by itself, which is no answer to a press.
            if (command === "finished_tasks") throw new Error("Not running");
            // The page asks once what hivectl has saved for the hive.
            if (command === "joined_hives") return [];
            commands.push(args?.enabled === undefined ? command : `${command}:${args.enabled}`);
            switch (command) {
              case "get_state":
                if (failure === "snapshot") throw new Error("Service is starting");
                return state;
              case "pause":
                state = {
                  ...state,
                  mode: "Paused",
                  reason: { Paused: { action: "Click Resume to continue" } },
                };
                return state;
              case "resume":
                state = { ...state, mode: "Working", reason: null };
                return state;
              case "set_no_new_tasks":
                state = { ...state, mode: args?.enabled ? "Draining" : "Working" };
                return state;
              case "start_contributing":
                state = { ...state, mode: "Working", reason: null };
                return state;
              case "restart_service":
                return null;
              default:
                throw new Error(`Unexpected Forager command: ${command}`);
            }
          },
        },
        event: {
          async listen(event: string, handler: (event: { payload: unknown }) => void) {
            if (failure === "listener") throw new Error("Listener unavailable");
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

const field = (page: Page, key: string) => page.locator(`dd[data-field="${key}"]`);

test("shows the running task: hive, repository, issue and running time", async ({ page }) => {
  await expect(field(page, "hive")).toHaveText("example-hive");
  await expect(field(page, "repository")).toHaveText("example-org/example-repo");
  await expect(field(page, "task")).toHaveText("#123");
  await expect(field(page, "elapsed")).toHaveText("18 min");
  await expect(field(page, "quota")).toHaveText("62% left · stops at your 20% reserve");
  await expect(page).toHaveTitle("Forager — Working");
});

test("tells working, paused, idle and needs-attention apart in words, colour and mark", async ({
  page,
}) => {
  const seen = new Map<string, { label: string; kind: string; mark: string; colour: string }>();
  const states: [string, Record<string, unknown>][] = [
    ["Working", {}],
    ["Paused", { reason: { Paused: { action: "Click Resume to continue" } } }],
    ["Idle", { task: null, reason: { NoWork: { action: "Wait for work to become available" } } }],
    [
      "NeedsAttention",
      {
        task: null,
        reason: {
          LoginExpired: { which: "github", action: "Sign in to GitHub again from the app" },
        },
      },
    ],
  ];
  for (const [mode, rest] of states) {
    await push(page, { mode, reason: null, ...rest });
    const badge = page.locator("#state");
    seen.set(mode, {
      label: (await page.locator("#state-label").textContent()) ?? "",
      kind: (await badge.getAttribute("data-kind")) ?? "",
      mark: await page.locator("#state-mark").innerHTML(),
      colour: await page
        .locator("#state-mark")
        .evaluate((el) => getComputedStyle(el).backgroundColor),
    });
  }
  for (const key of ["label", "kind", "mark", "colour"] as const) {
    expect(new Set([...seen.values()].map((s) => s[key])).size).toBe(4);
  }
  expect(seen.get("NeedsAttention")?.label).toBe("Needs attention");
  await expect(page.locator("#why")).toHaveText(
    "GitHub login expired. Sign in to GitHub again from the app.",
  );
  await expect(page).toHaveTitle("Forager — Needs attention");
});

test("announces state changes in a live region", async ({ page }) => {
  const live = page.getByRole("status");
  await expect(live).toHaveAttribute("aria-live", "polite");
  await expect(live).toHaveText("Forager: Working. example-org/example-repo #123.");
  await push(page, {
    mode: "Idle",
    task: null,
    reason: { QuotaReserveReached: { action: "Work will resume after your quota resets" } },
  });
  await expect(live).toHaveText(
    "Forager: Idle. Quota reserve reached; waiting for reset. Work will resume after your quota resets.",
  );
});

test("announces a new attention reason and links to its action", async ({ page }) => {
  await push(page, {
    mode: "NeedsAttention",
    task: null,
    reason: { LoginExpired: { which: "github", action: "Sign in to GitHub again from the app" } },
  });
  await expect(page.getByRole("status")).toContainText("GitHub login expired");
  await expect(page.getByRole("link", { name: "Open setup checklist" })).toHaveAttribute(
    "href",
    "first-run.html",
  );
  await push(page, {
    reason: { ConsentNeeded: { action: "Review and confirm the consent statement" } },
  });
  await expect(page.getByRole("status")).toContainText("Consent required before starting work");
  await expect(page.getByRole("link", { name: "Review consent" })).toHaveAttribute(
    "href",
    "consent.html",
  );
  await push(page, { mode: "Idle", reason: null });
  await expect(page.locator("#attention-action")).toBeHidden();
});

test("offers one action to resume the lending a restart paused", async ({ page }) => {
  await push(page, {
    mode: "NeedsAttention",
    task: null,
    relay: null,
    reason: { LendingPausedAfterRestart: { action: "Choose Start again on the Status page" } },
  });
  await expect(page.locator("#why")).toHaveText(
    "Your relay has not started again. Choose Start again on the Status page.",
  );
  const resume = page.getByRole("link", { name: "Start again" });
  await expect(resume).toBeVisible();

  // The action is the Start the choose-hive screen offers, not navigation.
  await resume.click();
  const commands = await page.evaluate(
    () => (window as unknown as { commands: string[] }).commands,
  );
  expect(commands).toContain("start_contributing");
  await expect(page.locator("#state-label")).toHaveText("Working");
});

test("clears a startup connection error when the first state event arrives", async ({ page }) => {
  await page.goto(`${simpleViewUrl}?failure=snapshot`);
  await expect(page.locator("#state")).toHaveAttribute("data-kind", "disconnected");
  await expect(page.locator("#state-label")).toHaveText("Not connected");
  await expect(page.locator("#connection-error")).toContainText("Service is starting");
  await push(page, {});
  await expect(page.locator("#state")).toHaveAttribute("data-kind", "working");
  await expect(page.locator("#connection-error")).toBeEmpty();
});

test("shows a lost service connection instead of the last state", async ({ page }) => {
  await page.evaluate(() => (window as unknown as { dropConnection(): void }).dropConnection());
  await expect(page.locator("#state")).toHaveAttribute("data-kind", "disconnected");
  await expect(page.locator("#state-label")).toHaveText("Not connected");
  await expect(page).toHaveTitle("Forager — Not connected");
  await expect(page.locator("#connection-error")).toHaveText(
    "Forager lost its connection to the background service and is trying to start it again. This window updates again when the service is back.",
  );
  await expect(page.locator("#details")).toBeEmpty();
  await expect(page.getByRole("button", { name: "Pause" })).toBeDisabled();
  await expect(page.getByRole("switch", { name: "No new tasks" })).toBeDisabled();

  // The next state from the service brings the page back.
  await push(page, {});
  await expect(page.locator("#state-label")).toHaveText("Working");
  await expect(page.locator("#connection-error")).toBeEmpty();
  await expect(field(page, "repository")).toHaveText("example-org/example-repo");
});

test("offers restarting the service while disconnected", async ({ page }) => {
  const restart = page.getByRole("button", { name: "Restart service" });
  await expect(restart).toBeHidden();
  await page.evaluate(() => (window as unknown as { dropConnection(): void }).dropConnection());
  await expect(restart).toBeVisible();

  // Asking for the restart disables the button; only a state from the
  // service brings the page, and the button, back.
  await restart.click();
  await expect(restart).toBeDisabled();
  const commands = await page.evaluate(
    () => (window as unknown as { commands: string[] }).commands,
  );
  expect(commands).toEqual(["get_state", "restart_service"]);

  // A restart that resolved without the service coming back — it died
  // again before watch_state reconnected — re-offers the action on the
  // next disconnect signal rather than leaving a disabled button behind.
  await page.evaluate(() => (window as unknown as { dropConnection(): void }).dropConnection());
  await expect(restart).toBeEnabled();

  await push(page, {});
  await expect(page.locator("#state-label")).toHaveText("Working");
  await expect(restart).toBeHidden();
  // A role query skips hidden elements, so find the hidden button by id.
  await expect(page.locator("#btn-restart-service")).toBeEnabled();
});

test("reports a failed service restart and offers it again", async ({ page }) => {
  await page.evaluate(() => (window as unknown as { dropConnection(): void }).dropConnection());
  await page.evaluate(() => {
    const { core } = (
      window as unknown as {
        foragerTest: { core: { invoke(command: string, args?: unknown): Promise<unknown> } };
      }
    ).foragerTest;
    const invoke = core.invoke;
    core.invoke = async (command, args) => {
      if (command === "restart_service") throw new Error("Service failed to start within timeout");
      return invoke(command, args);
    };
  });
  const restart = page.getByRole("button", { name: "Restart service" });
  await restart.click();
  await expect(page.locator("#error")).toContainText(
    "Forager could not restart the background service",
  );
  await expect(restart).toBeEnabled();
});

test("reports failure to subscribe to state updates", async ({ page }) => {
  await page.goto(`${simpleViewUrl}?failure=listener`);
  await expect(page.locator("#state")).toHaveAttribute("data-kind", "disconnected");
  await expect(page.locator("#connection-error")).toContainText("Listener unavailable");
  await expect(page.getByRole("switch", { name: "No new tasks" })).toBeDisabled();
});

test("Pause and Resume work from the keyboard", async ({ page }) => {
  const pause = page.getByRole("button", { name: "Pause" });
  await pause.focus();
  await page.keyboard.press("Enter");
  await expect(page.locator("#state-label")).toHaveText("Paused");
  const resume = page.getByRole("button", { name: "Resume" });
  await expect(resume).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(page.locator("#state-label")).toHaveText("Working");

  // The link in the Hive card is between the banner and the switch.
  await page.keyboard.press("Tab");
  await expect(page.getByRole("link", { name: "Choose another" })).toBeFocused();
  await page.keyboard.press("Tab");
  const noNew = page.getByRole("switch", { name: "No new tasks" });
  await expect(noNew).toBeFocused();
  await page.keyboard.press("Space");
  await expect(noNew).toBeChecked();
  await expect(page.locator("#state-label")).toHaveText("Finishing the current task");
  const commands = await page.evaluate(
    () => (window as unknown as { commands: string[] }).commands,
  );
  expect(commands).toEqual(["get_state", "pause", "resume", "set_no_new_tasks:true"]);
});

test("No new tasks follows service updates into and out of draining", async ({ page }) => {
  const noNew = page.getByRole("switch", { name: "No new tasks" });
  await expect(noNew).not.toBeChecked();
  await push(page, { mode: "Draining" });
  await expect(noNew).toBeChecked();
  await push(page, { mode: "Working" });
  await expect(noNew).not.toBeChecked();
});

test("No new tasks cannot be chosen while paused", async ({ page }) => {
  const noNew = page.getByRole("switch", { name: "No new tasks" });
  await push(page, { mode: "Paused" });
  await expect(noNew).toBeDisabled();
  await push(page, { mode: "Working" });
  await expect(noNew).toBeEnabled();
});

test("No new tasks reflects the command response rather than the requested setting", async ({
  page,
}) => {
  await page.evaluate(() => {
    const { core } = (
      window as unknown as {
        foragerTest: { core: { invoke(command: string, args?: unknown): Promise<unknown> } };
      }
    ).foragerTest;
    const invoke = core.invoke;
    core.invoke = async (command, args) => {
      const state = (await invoke(command, args)) as Record<string, unknown>;
      return command === "set_no_new_tasks" ? { ...state, mode: "Paused" } : state;
    };
  });
  const noNew = page.getByRole("switch", { name: "No new tasks" });
  await noNew.click();
  await expect(page.locator("#state-label")).toHaveText("Paused");
  await expect(noNew).not.toBeChecked();
});

test("has no accessibility violations in any state", async ({ page }) => {
  for (const mode of ["Working", "Paused", "Idle", "NeedsAttention"]) {
    await push(page, { mode });
    const results = await new AxeBuilder({ page }).analyze();
    expect(results.violations).toEqual([]);
  }
});
