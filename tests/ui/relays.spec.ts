import { expect, test, type Page } from "./scripted-service.ts";
import AxeBuilder from "@axe-core/playwright";
import { keepsTheKeyboard } from "./dialog-keyboard";
import { typeModel } from "./type-model";

// Opens the "Your relays" page on a scripted service that works for the hive
// "bees". `saved` is what hivectl lists as bees' named relays. As the real
// service does, a relay joins the state's list once it is started and leaves
// it when it is stopped. A model named "refused" is one the hive refuses.
async function open(page: Page, saved: string[], chosen = true): Promise<void> {
  await page.addInitScript(
    ({ saved, chosen }) => {
      type Row = Record<string, unknown> & { name: string };
      let running: Row[] = [];
      const roles: Record<string, string> = {};
      const calls: string[] = [];
      const state = () => ({
        mode: "Idle",
        reason: null,
        relay: null,
        hive: chosen ? { hub_url: "https://hub.example", hive_name: "bees" } : null,
        relay_model: { model: "opus", effort: "medium" },
        relays: running,
        relay_roles: roles,
      });
      const change = (name: string, next: Record<string, unknown>) => {
        running = running.map((row) => (row.name === name ? { ...row, ...next } : row));
      };
      Object.assign(window, {
        calls,
        foragerTest: {
          core: {
            async invoke(command: string, args: Record<string, string> = {}) {
              const changes = [
                "add_relay",
                "remove_relay",
                "start_contributing",
                "pause",
                "resume",
                "quit",
              ];
              if (changes.includes(command)) calls.push(`${command} ${JSON.stringify(args)}`);
              switch (command) {
                case "get_state":
                  return state();
                case "joined_hives":
                  return [{ name: "bees", hub: "", active: true, disabled: false, relays: saved }];
                case "check_hive_rules":
                  return {
                    can_start: args.model !== "refused",
                    why: "This hive does not accept that model.",
                    accepted_models: ["opus", "sonnet"],
                    min_effort: null,
                  };
                case "add_relay":
                  saved = [...saved, args.name];
                  if (args.role) roles[args.name] = args.role;
                  return state();
                case "remove_relay":
                  saved = saved.filter((name) => name !== args.name);
                  return state();
                case "start_contributing":
                  if (args.relay === undefined || args.relay === "broken")
                    throw "The relay could not be started (RELAY_START_FAILED)";
                  running = [
                    ...running,
                    {
                      name: args.relay,
                      mode: "Working",
                      relay: null,
                      reason: null,
                      quota: null,
                      role: roles[args.relay],
                      task: { repository: "owner/repo", issue_or_pr: "#7" },
                    },
                  ];
                  return state();
                case "pause":
                  change(args.relay, { mode: "Paused" });
                  return state();
                case "resume":
                  change(args.relay, { mode: "Working" });
                  return state();
                case "quit":
                  running = running.filter((row) => row.name !== args.relay);
                  return state();
                default:
                  throw new Error(`Unexpected Forager command: ${command}`);
              }
            },
          },
          event: { listen: async () => () => {} },
        },
      });
    },
    { saved, chosen },
  );
  await page.goto("/relays.html");
}

const calls = (page: Page) => page.evaluate(() => (window as unknown as { calls: string[] }).calls);
const row = (page: Page, name: string) =>
  page.getByRole("listitem").filter({ has: page.getByRole("heading", { name, exact: true }) });

test("adds a relay with its role, then starts, pauses and stops it alone", async ({ page }) => {
  await open(page, []);
  await expect(row(page, "bees")).toContainText("Not running");
  // The card says whose relay it is, and what it runs with.
  await expect(row(page, "bees")).toContainText("The hive's own relay");
  await expect(row(page, "bees")).toContainText("AI tool");
  await expect(row(page, "bees")).toContainText("Claude Code");
  await expect(row(page, "bees")).toContainText("opus · effort medium");
  // The model and effort saved for the hive's own relay are filled in.
  await expect(page.getByLabel("Model", { exact: true })).toHaveValue("opus");
  await expect(page.getByLabel("Effort")).toHaveValue("medium");

  await page.getByLabel("Name", { exact: true }).fill("bees-review");
  await page.getByLabel("Agent role (optional)").fill("Reviewer");
  await page.getByRole("button", { name: "Add relay" }).click();
  await expect(page.getByRole("status")).toHaveText("Added bees-review. Choose Start to run it.");
  const relay = row(page, "bees-review");
  await expect(relay).toContainText("Not started by Forager");
  await expect(relay).toContainText("A relay you added");
  await expect(relay).toContainText("reviewer");

  await relay.getByRole("button", { name: "Start" }).click();
  await expect(relay).toContainText("Working");
  await expect(relay).toContainText("owner/repo #7");
  await relay.getByRole("button", { name: "Pause" }).click();
  await expect(relay).toContainText("Paused");
  await relay.getByRole("button", { name: "Resume" }).click();
  await stop(page, "bees-review").click();
  await confirmStop(page);
  await expect(relay).toContainText("Not started by Forager");

  expect(await calls(page)).toEqual([
    'add_relay {"name":"bees-review","role":"reviewer","model":"opus","effort":"medium","tool":"claude"}',
    'start_contributing {"relay":"bees-review"}',
    'pause {"relay":"bees-review"}',
    'resume {"relay":"bees-review"}',
    'quit {"relay":"bees-review","finishFirst":false}',
  ]);
});

test("does not add a relay with a model the hive refuses", async ({ page }) => {
  await open(page, []);
  await page.getByLabel("Name", { exact: true }).fill("bees-scan");
  await typeModel(page, "refused");
  await page.getByRole("button", { name: "Add relay" }).click();
  await expect(page.getByRole("alert")).toHaveText(
    "Could not add bees-scan: This hive does not accept that model.",
  );
  expect(await calls(page)).toEqual([]);
});

test("removing a relay asks first", async ({ page }) => {
  await open(page, ["bees-scan"]);
  const remove = row(page, "bees-scan").getByRole("button", { name: "Remove" });
  await remove.click();
  const dialog = page.getByRole("dialog");
  await dialog.getByRole("button", { name: "Cancel" }).click();
  expect(await calls(page)).toEqual([]);

  await remove.click();
  await dialog.getByRole("button", { name: "Remove" }).click();
  await expect(row(page, "bees-scan")).toHaveCount(0);
  expect(await calls(page)).toEqual(['remove_relay {"name":"bees-scan"}']);
});

test("the remove dialog keeps the keyboard inside it, and Escape leaves it", async ({ page }) => {
  await open(page, ["bees-scan"]);
  const remove = row(page, "bees-scan").getByRole("button", { name: "Remove" });
  await remove.focus();
  await page.keyboard.press("Enter");
  const dialog = page.getByRole("dialog", { name: "Remove this relay?" });
  await expect(dialog).toBeVisible();
  await keepsTheKeyboard(page, dialog);

  await page.keyboard.press("Escape");
  await expect(dialog).toBeHidden();
  await expect(remove).toBeFocused();
  expect(await calls(page)).toEqual([]);
});

test("a relay that does not start says why, without an internal code", async ({ page }) => {
  await open(page, ["broken"]);
  await row(page, "broken").getByRole("button", { name: "Start" }).click();
  // The error is on that relay's card only.
  await expect(row(page, "broken").getByRole("alert")).toHaveText(
    "Could not start broken: The relay could not be started",
  );
});

test("a failed Start on the hive's own relay stays on its card", async ({ page }) => {
  await open(page, []);
  const card = row(page, "bees");
  await card.getByRole("button", { name: "Start" }).click();
  await expect(card.getByRole("alert")).toHaveText(
    "Could not start bees: The relay could not be started",
  );
});

// The page with a scripted service whose relay `stubborn` cannot be stopped
// while it runs, whose hive list fails to read the first `failures` times,
// whose consent is missing when `consent` is, and whose state cannot be read
// while `down` is set. `stopAnotherWay(name)` has the relay stop by itself, as
// a terminal would; `revive()` has the service answer again.
const openWithTrouble = async (
  page: Page,
  stubborn: string,
  failures = 0,
  consent: "Ok" | "Missing" = "Ok",
  down = false,
) => {
  await page.addInitScript(
    ({ stubborn, failures, consent, down }) => {
      type Row = Record<string, unknown> & { name: string };
      const task = { repository: "owner/repo", issue_or_pr: "#7" };
      let running: Row[] =
        consent === "Ok"
          ? [{ name: stubborn, mode: "Working", relay: null, reason: null, quota: null, task }]
          : [];
      let reads = 0;
      let silent = down;
      const handlers = new Map<string, ((event: { payload: unknown }) => void)[]>();
      const calls: string[] = [];
      const state = () => ({
        mode: "Idle",
        reason: null,
        relay: null,
        hive: { hub_url: "https://hub.example", hive_name: "bees" },
        relay_model: { model: "opus", effort: "medium" },
        setup: {
          consent:
            consent === "Ok"
              ? "Ok"
              : { Missing: { fix: "Review and confirm the consent statement" } },
        },
        relays: running,
        relay_roles: {},
      });
      Object.assign(window, {
        calls,
        // The relay stops another way, as `hivectl relay stop` in a terminal.
        stopAnotherWay(name: string) {
          running = running.filter((row) => row.name !== name);
          for (const handler of handlers.get("forager://state") ?? [])
            handler({ payload: state() });
        },
        // The background service answers again, as a restart would.
        revive() {
          silent = false;
          for (const handler of handlers.get("forager://state") ?? [])
            handler({ payload: state() });
        },
        foragerTest: {
          core: {
            async invoke(command: string, args: Record<string, string> = {}) {
              calls.push(`${command} ${JSON.stringify(args)}`);
              switch (command) {
                case "get_state":
                  if (silent) throw "the socket was not there";
                  return state();
                case "joined_hives":
                  if (reads++ < failures) throw "hivectl did not answer (HIVECTL_FAILED)";
                  return [
                    { name: "bees", hub: "", active: true, disabled: false, relays: [stubborn] },
                  ];
                case "quit":
                  // The stop fails while the relay runs.
                  if (running.some((row) => row.name === args.relay))
                    throw "The relay could not be stopped (RELAY_STOP_FAILED)";
                  return state();
                default:
                  throw new Error(`Unexpected Forager command: ${command}`);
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
    },
    { stubborn, failures, consent, down },
  );
  await page.goto("/relays.html");
};

test("Start on a card leads to the consent first, and starts nothing", async ({ page }) => {
  await openWithTrouble(page, "docs", 0, "Missing");
  // Keep what the page sends where it outlives the page.
  await page.evaluate(() => {
    const core = (window as unknown as { foragerTest: { core: { invoke: Function } } }).foragerTest
      .core;
    const invoke = core.invoke;
    core.invoke = (command: string, args?: unknown) => {
      const sent = JSON.parse(sessionStorage.getItem("sent") ?? "[]");
      sessionStorage.setItem("sent", JSON.stringify([...sent, command]));
      return invoke(command, args);
    };
  });
  await row(page, "docs").getByRole("button", { name: "Start" }).click();
  await page.waitForURL(/\/consent/);
  // Nothing started before the person has agreed.
  const sent: string[] = await page.evaluate(() =>
    JSON.parse(sessionStorage.getItem("sent") ?? "[]"),
  );
  expect(sent.filter((command) => command.startsWith("start"))).toEqual([]);
  const calls = await page.evaluate(() => (window as unknown as { calls: string[] }).calls);
  expect(calls.filter((command) => command.startsWith("start"))).toEqual([]);
});

test("an error on a card goes when what it says is no longer true", async ({ page }) => {
  await openWithTrouble(page, "docs");
  const card = row(page, "docs");
  // The stop fails: the error is on that relay's card, and stays while the
  // relay still runs.
  await card.getByRole("button", { name: "Stop: docs", exact: true }).click();
  await confirmStop(page);
  await expect(card.getByRole("alert")).toHaveText(
    "Could not stop docs: The relay could not be stopped",
  );
  // The relay stops another way: the message about the failed stop is no
  // longer true, and goes without a button press.
  await page.evaluate(() =>
    (window as unknown as { stopAnotherWay: (name: string) => void }).stopAnotherWay("docs"),
  );
  await expect(card.getByRole("alert")).toHaveCount(0);
  await expect(card).toContainText("Not started by Forager");
});

test("a message about a hive list that failed to read goes when it reads", async ({ page }) => {
  await openWithTrouble(page, "docs", 1);
  // The first read failed: the page says so above the list.
  await expect(page.getByRole("alert")).toHaveText(
    "Could not read your relays from hivectl: hivectl did not answer",
  );
  await expect(row(page, "docs")).toContainText("Working");
  // The window is looked at again: the list reads, and the message goes.
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  await expect(page.getByRole("alert")).toHaveText("");
});

test("a message about a service that did not answer goes when it answers", async ({ page }) => {
  await openWithTrouble(page, "docs", 0, "Ok", true);
  await expect(page.getByRole("alert")).toHaveText(
    "Forager's background service is not answering: the socket was not there",
  );
  // The service comes back: the message goes without a button press.
  await page.evaluate(() => (window as unknown as { revive: () => void }).revive());
  await expect(page.getByRole("alert")).toHaveText("");
  await expect(row(page, "docs")).toContainText("Working");
});

test("without a chosen hive the page says to choose one", async ({ page }) => {
  await open(page, [], false);
  await expect(page.locator("#no-hive")).toBeVisible();
  await expect(page.locator("#add-section")).toBeHidden();
});

test("has no accessibility violations in the light scheme", async ({ page }) => {
  await page.emulateMedia({ colorScheme: "light" });
  await open(page, ["bees-scan"]);
  await expect(row(page, "bees-scan")).toBeVisible();
  expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
});

test("has no accessibility violations in the dark scheme", async ({ page }) => {
  await page.emulateMedia({ colorScheme: "dark" });
  await open(page, ["bees-scan"]);
  await expect(row(page, "bees-scan")).toBeVisible();
  // Contrast is measured apart, as in dark-contrast.spec.ts: axe takes a page
  // without a background to be white, so the colour the browser paints is
  // named, and it misreads the browser's own dark button face, so buttons are
  // left out of that rule only.
  await page.addStyleTag({ content: ":root { background-color: Canvas; }" });
  const others = await new AxeBuilder({ page }).disableRules(["color-contrast"]).analyze();
  expect(others.violations).toEqual([]);
  const contrast = await new AxeBuilder({ page })
    .withRules(["color-contrast"])
    .exclude("button")
    .analyze();
  expect(contrast.violations).toEqual([]);
});

// Has the scripted service answer `command` only once `release` is called.
const hold = (page: Page, command: string) =>
  page.evaluate((command) => {
    const { core } = window.foragerTest;
    const invoke = core.invoke;
    let release = () => {};
    const released = new Promise<void>((resolve) => (release = resolve));
    core.invoke = async <T>(name: string, args?: Record<string, unknown>): Promise<T> => {
      if (name === command) await released;
      return invoke<T>(name, args);
    };
    Object.assign(window, { release });
  }, command);
const release = (page: Page) =>
  page.evaluate(() => (window as unknown as { release(): void }).release());

const stop = (page: Page, name: string) =>
  row(page, name).getByRole("button", { name: `Stop: ${name}`, exact: true });
const confirmStop = (page: Page) =>
  page.getByRole("dialog").getByRole("button", { name: "Hand the task back and stop now" }).click();

// The page with bees-review at work and the start of `next` under way.
const openWhileStarting = async (page: Page, next: string) => {
  await open(page, ["bees-review", next]);
  await row(page, "bees-review").getByRole("button", { name: "Start" }).click();
  await expect(page.getByRole("status")).toHaveText("Started bees-review.");
  await hold(page, "start_contributing");
  await row(page, next).getByRole("button", { name: "Start" }).click();
  await expect(page.getByRole("status")).toHaveText(`Starting ${next}…`);
};

test("a button pressed while another relay starts says to wait, and works afterwards", async ({
  page,
}) => {
  await openWhileStarting(page, "bees-scan");
  await stop(page, "bees-review").press("Enter");
  await expect(page.getByRole("alert")).toHaveText(
    "Forager is still starting bees-scan. Try again when that is done.",
  );
  // The line that says what is running stays, and so does the keyboard focus.
  await expect(page.getByRole("status")).toHaveText("Starting bees-scan…");
  await expect(stop(page, "bees-review")).toBeFocused();

  await release(page);
  await expect(page.getByRole("status")).toHaveText("Started bees-scan.");
  await expect(page.getByRole("alert")).toHaveText("");
  expect((await calls(page)).filter((call) => call.startsWith("quit"))).toEqual([]);

  await stop(page, "bees-review").press("Enter");
  await confirmStop(page);
  await expect(row(page, "bees-review")).toContainText("Not started by Forager");
});

test("Remove and Add relay say to wait too, inside the window", async ({ page }) => {
  await page.setViewportSize({ width: 600, height: 500 });
  await openWhileStarting(page, "bees-scan");
  const wait = "Forager is still starting bees-scan. Try again when that is done.";
  await row(page, "bees-scan").getByRole("button", { name: "Remove" }).click();
  await expect(page.getByRole("alert")).toHaveText(wait);
  await expect(page.getByRole("alert")).toBeInViewport();
  await expect(page.getByRole("dialog")).toBeHidden();

  // The form is at the end of the page, and the line at its top.
  await page.getByLabel("Name", { exact: true }).fill("bees-docs");
  await page.getByRole("button", { name: "Add relay" }).click();
  await expect(page.getByRole("alert")).toHaveText(wait);
  await expect(page.getByRole("alert")).toBeInViewport();
  await expect(page.getByLabel("Name", { exact: true })).toHaveValue("bees-docs");

  await release(page);
  await expect(page.getByRole("status")).toHaveText("Started bees-scan.");
  expect((await calls(page)).filter((call) => call.startsWith("add_relay"))).toEqual([]);
});

test("the wait line makes way for why the start failed", async ({ page }) => {
  await openWhileStarting(page, "broken");
  await stop(page, "bees-review").click();
  await expect(page.getByRole("alert")).toHaveText(
    "Forager is still starting broken. Try again when that is done.",
  );
  await release(page);
  await expect(row(page, "broken").getByRole("alert")).toHaveText(
    "Could not start broken: The relay could not be started",
  );
  await expect(page.getByRole("status")).toHaveText("");
});

test("a button pressed as soon as the page says Started is not lost", async ({ page }) => {
  await openWhileStarting(page, "bees-scan");
  // Pressed by the page itself, in the moment the line changes.
  await stop(page, "bees-review").evaluate((button: HTMLElement) => {
    const status = document.getElementById("status")!;
    new MutationObserver(() => {
      if (status.textContent === "Started bees-scan.") button.click();
    }).observe(status, { childList: true });
  });
  await release(page);
  await expect(row(page, "bees-scan")).toContainText("Working");
  await confirmStop(page);
  await expect(row(page, "bees-review")).toContainText("Not started by Forager");
});
