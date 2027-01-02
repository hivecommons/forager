import { expect, test } from "./scripted-service.ts";
import type { Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

// Your hives on the Hives page: a row for each hive hivectl has, and the
// button that makes another one the chosen hive.

const LOCALHOST = "Forager cannot use localhost here. The agent runs in a container.";
const UNENCRYPTED = "The address of home starts with http://, so the connection is not encrypted.";
const profile = (name: string, address: string, more: object = {}) => ({
  name,
  hub: `${address.replace(/^http/, "ws")}/contribute`,
  active: false,
  disabled: false,
  ...more,
});
const alpha = profile("alpha", "https://alpha.example", { active: true });
const garden = profile("garden", "https://hive.garden.example", { relays: ["garden-2"] });
const home = profile("home", "http://hive.home.example:3001");
const HIVES = [alpha, garden, home];
const listing = {
  name: "alpha",
  title: "Alpha hive",
  description: "Works on alpha.",
  open_work: 12,
  hub_url: alpha.hub,
  joined: true,
};
type Profile = typeof alpha;
const state = (hive: Profile | null, more: object = {}) => ({
  mode: "Idle",
  reason: null,
  relay: null,
  task: null,
  quota_reserve_percent: 20,
  relay_model: { model: "claude-opus-5-5", effort: "high" },
  setup: { consent: "Ok" },
  hive: hive && { hub_url: hive.hub, hive_name: hive.name },
  ...more,
});

type Call = [command: string, args: Record<string, unknown>];
type Script = { calls: Call[]; answers: Record<string, unknown> };

// The page over a scripted service. An answer that is a text is a failure. The
// service refuses to join "home" until its address is accepted, as the real
// one does.
const open = async (page: Page, answers: Record<string, unknown> = {}, chosen = alpha) => {
  await page.addInitScript(
    ({ first, answers, listing, hives, UNENCRYPTED }) => {
      type Call = [string, Record<string, unknown>];
      let now = first as Record<string, unknown>;
      const calls: Call[] = [];
      const all: Record<string, unknown> = {
        default_hub: "https://hub.example",
        list_hub_hives: [listing],
        joined_hives: hives,
        offered_models: { models: ["claude-opus-5-5"], all_answered: true },
        check_hive_rules: { can_start: true, why: null, accepted_models: [], min_effort: null },
        ...answers,
      };
      const accepted = () => calls.some(([command]) => command === "accept_http");
      Object.assign(window, {
        calls,
        answers: all,
        foragerTest: {
          core: {
            async invoke(command: string, args: Record<string, unknown> = {}) {
              calls.push([command, args]);
              if (typeof all[command] === "string" && command !== "default_hub") throw all[command];
              if (command === "join_hive") {
                if (args.hive === "home" && !accepted()) throw `${UNENCRYPTED} (HTTP_NOT_ACCEPTED)`;
                now = { ...now, hive: { hub_url: args.address, hive_name: args.hive } };
              }
              if (/^(get_state|accept_http|join_hive|set_relay_model)$/.test(command)) return now;
              if (all[command] !== undefined) return all[command];
              throw new Error(`The test has no answer for ${command}`);
            },
          },
          event: { listen: async () => () => {} },
        },
      });
    },
    { first: state(chosen), answers, listing, hives: HIVES, UNENCRYPTED },
  );
  await page.goto("/choose-hive");
  await expect(page.getByRole("status")).not.toHaveText("Loading hives…");
};

const answer = (page: Page, command: string, what: unknown) =>
  page.evaluate(
    ([command, what]) => {
      (window as unknown as Script).answers[command as string] = what;
    },
    [command, what],
  );
const calls = async (page: Page, ...commands: string[]) =>
  (await page.evaluate(() => (window as unknown as Script).calls)).filter(([command]) =>
    commands.includes(command),
  );
const comeBack = (page: Page) => page.evaluate(() => void window.dispatchEvent(new Event("focus")));
const yours = (page: Page) => page.getByRole("region", { name: "Your hives" });
const row = (page: Page, name: string) =>
  yours(page)
    .getByRole("listitem")
    .filter({ has: page.getByRole("heading", { name, exact: true }) });
const workFor = (page: Page, name: string) =>
  yours(page).getByRole("button", { name: `Work for ${name}`, exact: true });
const card = (page: Page) => page.locator("#chosen-name");
const said = (page: Page) => page.locator("#joined-status");
const accept = "I accept an unencrypted connection to this hive";

test("each hive has its name, what there is to know, its address and a button", async ({
  page,
}) => {
  await open(page);
  await expect(yours(page).locator("h3")).toHaveText(["alpha", "garden", "home"]);
  await expect(row(page, "alpha").locator(".chip")).toHaveText(["Chosen"]);
  await expect(row(page, "garden").locator(".chip")).toHaveText(["Not on the hub"]);
  await expect(row(page, "home").locator(".chip")).toHaveText(["Not on the hub", "Not encrypted"]);
  await expect(yours(page).locator(".row-desc")).toHaveText([
    "https://alpha.example",
    "https://hive.garden.example",
    "http://hive.home.example:3001",
  ]);
  await expect(yours(page).getByRole("button")).toHaveText(["Work for garden", "Work for home"]);
  await expect(yours(page)).toContainText("Forager works for the chosen one.");
  await expect(page.locator("main h2")).toHaveText([
    // A link can open a hive in its own card instead of this one.
    "Before you start",
    "Before you start",
    "Your hives",
    "Hives on this hub",
    "Join a hive by its address",
    // The saved-tool dialog asks its question only when it is opened.
    "",
  ]);
  // One hive is one hive.
  await expect(page.getByRole("status")).toHaveText("1 hive on this hub.");
});

test("the button makes that hive the chosen one, by its own name and address", async ({ page }) => {
  await open(page);
  await workFor(page, "garden").press("Enter");
  await expect(card(page)).toHaveText("garden");
  expect(await calls(page, "accept_http", "find_hive", "join_hive")).toEqual([
    ["join_hive", { hub: garden.hub, address: garden.hub, hive: "garden" }],
    // What the card of a hive that is not on the hub asks.
    ["find_hive", { address: garden.hub }],
  ]);
  await expect(yours(page).getByRole("button")).toHaveText(["Work for alpha", "Work for home"]);
  await expect(row(page, "garden").locator(".chip")).toHaveText(["Chosen", "Not on the hub"]);
  await expect(yours(page).getByRole("heading", { name: "garden" })).toBeFocused();
  await expect(said(page)).toBeEmpty();
});

test("two hives at one address are each chosen by their own name", async ({ page }) => {
  const twin = { ...garden, name: "garden-two" };
  await open(page, { joined_hives: [garden, twin] }, garden);
  await expect(yours(page).getByRole("button")).toHaveText(["Work for garden-two"]);
  await workFor(page, "garden-two").click();
  await expect(card(page)).toHaveText("garden-two");
  await expect(yours(page).getByRole("button")).toHaveText(["Work for garden"]);
  await workFor(page, "garden").click();
  await expect(card(page)).toHaveText("garden");
  const asked = await calls(page, "join_hive");
  expect(asked.map(([, args]) => [args.hive, args.address])).toEqual([
    ["garden-two", garden.hub],
    ["garden", garden.hub],
  ]);
});

test("an unencrypted hive is chosen only once that is accepted", async ({ page }) => {
  await open(page);
  await workFor(page, "home").click();
  const warning = row(page, "home").getByRole("heading", { name: /not encrypted/ });
  await expect(warning).toBeFocused();
  await expect(workFor(page, "home")).toHaveCount(1);
  await expect(workFor(page, "home")).toBeDisabled();
  await expect(card(page)).toHaveText("Alpha hive");
  await expect(page.getByRole("status")).toBeEmpty();

  // Coming back to the window keeps the box as it is, also in a new list.
  await row(page, "home").getByLabel(accept).check();
  await answer(page, "joined_hives", [home, alpha]);
  await comeBack(page);
  await expect(yours(page).locator("li")).toHaveCount(2);
  await expect(row(page, "home").getByLabel(accept)).toBeChecked();
  await expect(row(page, "home").getByLabel(accept)).toBeFocused();

  await row(page, "home").getByRole("button", { name: "Cancel" }).click();
  await expect(row(page, "home").getByRole("checkbox")).toHaveCount(0);
  await expect(workFor(page, "home")).toBeFocused();
  expect(await calls(page, "accept_http")).toEqual([]);

  await workFor(page, "home").click();
  await row(page, "home").getByLabel(accept).check();
  await workFor(page, "home").click();
  await expect(card(page)).toHaveText("home");
  const [saved, joined] = (await calls(page, "accept_http", "join_hive")).slice(-2);
  expect(saved).toEqual(["accept_http", { hive: "home", address: home.hub }]);
  expect(joined).toEqual(["join_hive", { hub: home.hub, address: home.hub, hive: "home" }]);
  await expect(row(page, "home").getByRole("checkbox")).toHaveCount(0);
});

test("a hive that cannot be chosen says why, and the chosen one stays", async ({ page }) => {
  await open(page, { join_hive: `${LOCALHOST} (ADDRESS_REFUSED)` });
  await workFor(page, "garden").press("Enter");
  await expect(said(page)).toHaveText(`Could not join garden: ${LOCALHOST}`);
  await expect(said(page)).toBeInViewport({ ratio: 1 });
  await expect(page.getByRole("status")).toBeEmpty();
  await expect(workFor(page, "garden")).toBeFocused();
  await expect(card(page)).toHaveText("Alpha hive");
});

test("a hive turned off in hivectl says so and can still be chosen", async ({ page }) => {
  await open(page, { joined_hives: [alpha, { ...garden, disabled: true }] });
  const off = "Taking no new work: it is turned off in hivectl.";
  await expect(row(page, "garden")).toContainText(off);
  await expect(row(page, "alpha")).not.toContainText(off);
  await workFor(page, "garden").click();
  await expect(card(page)).toHaveText("garden");
  await expect(row(page, "garden")).toContainText(off);
});

test("no hive is called not on the hub while the hub's list was not read", async ({ page }) => {
  await open(page, { list_hub_hives: "the hub answered 503" });
  await expect(page.getByRole("status")).toContainText("the hub answered 503");
  await expect(yours(page).locator("h3")).toHaveCount(3);
  await expect(yours(page).locator(".chip")).toHaveText(["Chosen", "Not encrypted"]);
});

test("the focus stays on a hive when the list changes under it", async ({ page }) => {
  await open(page);
  await workFor(page, "home").focus();
  // The same list again: the very same button is still there.
  const button = await workFor(page, "home").elementHandle();
  await comeBack(page);
  await expect.poll(async () => (await calls(page, "joined_hives")).length).toBe(2);
  expect(await button?.evaluate((made) => made.isConnected)).toBe(true);

  await answer(page, "joined_hives", [home, alpha]);
  await comeBack(page);
  await expect(yours(page).locator("li")).toHaveCount(2);
  await expect(workFor(page, "home")).toBeFocused();
  await answer(page, "joined_hives", [alpha]);
  await comeBack(page);
  await expect(yours(page).getByRole("heading", { name: "Your hives" })).toBeFocused();
});

for (const colorScheme of ["light", "dark"] as const)
  test(`${colorScheme}: the list fits the smallest window and is accessible`, async ({ page }) => {
    await page.emulateMedia({ colorScheme });
    await page.setViewportSize({ width: 600, height: 500 });
    const long = "a-long-name-without-a-space".repeat(2);
    const far = profile(long, `http://${long}.example/${long}`, { disabled: true });
    await open(page, {
      joined_hives: [alpha, far, home],
      join_hive: `${UNENCRYPTED} (HTTP_NOT_ACCEPTED)`,
    });
    await expect(workFor(page, long)).toBeVisible();
    await workFor(page, "home").click();
    await expect(yours(page).getByLabel(accept)).toBeVisible();
    const wide = await page.evaluate(() =>
      [document.documentElement, ...document.querySelectorAll("#joined, #joined *")]
        .filter(
          (el) => el.scrollWidth > el.clientWidth && getComputedStyle(el).display !== "inline",
        )
        .map((el) => `${el.tagName}.${el.className}`),
    );
    expect(wide).toEqual([]);
    for (const control of await yours(page).locator("button, input").all()) {
      const box = await control.boundingBox();
      expect(box && box.x >= 0 && box.x + box.width <= 600).toBe(true);
    }
    expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
  });
