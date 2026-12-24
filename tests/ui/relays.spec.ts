import { expect, test, type Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";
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
        __TAURI__: {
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
                  if (args.relay === "broken")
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
                  throw new Error(`Unexpected Tauri command: ${command}`);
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
  await expect(row(page, "bees")).toContainText("Not running.");
  // The model and effort saved for the hive's own relay are filled in.
  await expect(page.getByLabel("Model", { exact: true })).toHaveValue("opus");
  await expect(page.getByLabel("Effort")).toHaveValue("medium");

  await page.getByLabel("Name", { exact: true }).fill("bees-review");
  await page.getByLabel("Agent role (optional)").fill("Reviewer");
  await page.getByRole("button", { name: "Add relay" }).click();
  await expect(page.getByRole("status")).toHaveText("Added bees-review. Choose Start to run it.");
  const relay = row(page, "bees-review");
  await expect(relay).toContainText("Not started by Forager (role: reviewer)");

  await relay.getByRole("button", { name: "Start" }).click();
  await expect(relay).toContainText("Working (role: reviewer) — owner/repo #7");
  await relay.getByRole("button", { name: "Pause" }).click();
  await expect(relay).toContainText("Paused");
  await relay.getByRole("button", { name: "Resume" }).click();
  await relay.getByRole("button", { name: "Hand the task back and stop" }).click();
  await expect(relay).toContainText("Not started by Forager");

  expect(await calls(page)).toEqual([
    'add_relay {"name":"bees-review","role":"reviewer","model":"opus","effort":"medium"}',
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

test("a relay that does not start says why, without an internal code", async ({ page }) => {
  await open(page, ["broken"]);
  await row(page, "broken").getByRole("button", { name: "Start" }).click();
  await expect(page.getByRole("alert")).toHaveText(
    "Could not start broken: The relay could not be started",
  );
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
