import { expect, test } from "./scripted-service.ts";
import type { Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

// Joining a hive by its own address on the Hives page, and the warning before
// the first connection to one whose address starts with http://.

const HTTP = "http://hive.home.example:3001";
const HTTPS = "https://hive.garden.example";
const LOCALHOST = "Forager cannot use localhost here. The agent runs in a container.";
const listed = {
  name: "alpha",
  title: "Alpha hive",
  description: "Works on alpha.",
  open_work: 12,
  hub_url: "wss://alpha.example/contribute",
  joined: true,
};
const found = (shown: string, more: object = {}) => ({
  name: "home",
  shown,
  address: `${shown.replace(/^http/, "ws")}/contribute`,
  http: shown.startsWith("http:"),
  accepted: false,
  joined: false,
  name_taken: null,
  open_work: 5,
  description: "Bees at home.",
  ...more,
});
const state = (hive: object | null, more: object = {}) => ({
  mode: "Idle",
  reason: null,
  relay: null,
  task: null,
  quota_reserve_percent: 20,
  relay_model: { model: "claude-opus-5-5", effort: "high" },
  setup: { consent: "Ok" },
  hive,
  ...more,
});
const home = { hub_url: `ws${HTTP.slice(4)}/contribute`, hive_name: "home" };
const outside = state(home, { http_unaccepted: true });

type Call = [command: string, args: Record<string, unknown>];
type Script = { calls: Call[]; answers: Record<string, unknown> };

// The page over a scripted service. An answer that is a text is a failure.
const open = async (page: Page, first: object, answers: Record<string, unknown> = {}) => {
  await page.addInitScript(
    ({ first, answers, listed, joined }) => {
      let now = first as Record<string, unknown>;
      const calls: Call[] = [];
      const all: Record<string, unknown> = {
        default_hub: "https://hub.example",
        list_hub_hives: [listed],
        joined_hives: [],
        offered_models: { models: ["claude-opus-5-5"], all_answered: true },
        check_hive_rules: { can_start: true, why: null, accepted_models: [], min_effort: null },
        ...answers,
      };
      type Call = [string, Record<string, unknown>];
      Object.assign(window, {
        calls,
        answers: all,
        foragerTest: {
          core: {
            async invoke(command: string, args: Record<string, unknown> = {}) {
              calls.push([command, args]);
              if (typeof all[command] === "string" && command !== "default_hub") throw all[command];
              if (command === "accept_http") now = { ...now, http_unaccepted: false };
              if (command === "join_hive")
                now = { ...joined, hive: { hub_url: args.address, hive_name: args.hive } };
              if (/^(get_state|accept_http|join_hive|set_relay_model)$/.test(command)) return now;
              if (all[command] !== undefined) return all[command];
              throw new Error(`The test has no answer for ${command}`);
            },
          },
          event: { listen: async () => () => {} },
        },
      });
    },
    { first, answers, listed, joined: state(null) },
  );
  await page.goto("/choose-hive");
  await expect(page.locator("#hives h3")).toHaveText(["Alpha hive"]);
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
const section = (page: Page) => page.getByRole("region", { name: "Join a hive by its address" });
const setup = (page: Page) => page.getByRole("region", { name: "Before you start" });
const lookUp = async (page: Page, address: string) => {
  await section(page).getByLabel("Address").fill(address);
  await section(page).getByLabel("Address").press("Enter");
};
const joinButton = (page: Page) => section(page).getByRole("button", { name: "Join", exact: true });
const accept = "I accept an unencrypted connection to this hive";

test("a hive at an https address is shown before it is joined", async ({ page }) => {
  await open(page, state(null), { find_hive: found(HTTPS, { open_work: 8 }) });
  await lookUp(page, HTTPS);
  await expect(section(page).getByRole("heading", { name: "home", exact: true })).toBeFocused();
  await expect(section(page)).toContainText("Not on the hub");
  await expect(section(page)).toContainText("8 open tasks");
  await expect(section(page).locator("code")).toHaveText(HTTPS);
  await expect(section(page)).toContainText("join it only if you know who runs it");
  await expect(section(page).getByRole("checkbox")).toHaveCount(0);
  expect(await calls(page, "find_hive", "join_hive")).toEqual([["find_hive", { address: HTTPS }]]);

  await joinButton(page).click();
  await expect(setup(page).locator("#chosen-name")).toHaveText("home");
  const { address } = found(HTTPS);
  expect(await calls(page, "accept_http", "join_hive")).toEqual([
    ["join_hive", { hub: address, address, hive: "home" }],
  ]);
  await expect(section(page).getByRole("heading", { name: "home", exact: true })).toHaveCount(0);
  await expect(setup(page).locator(".chip")).toHaveText(["Chosen", "Not on the hub"]);
});

test("Join waits for the box of an http address, which is saved first", async ({ page }) => {
  await open(page, state(null), { find_hive: found(HTTP) });
  await lookUp(page, HTTP);
  await expect(section(page)).toContainText("This connection is not encrypted");
  await expect(section(page)).toContainText("until its address changes");
  await expect(joinButton(page)).toBeDisabled();
  await section(page).getByLabel(accept).check();
  await expect(joinButton(page)).toBeEnabled();
  await section(page).getByLabel(accept).uncheck();
  await expect(joinButton(page)).toBeDisabled();

  await section(page).getByLabel(accept).check();
  await joinButton(page).click();
  await expect(setup(page).locator("#chosen-name")).toHaveText("home");
  const { address } = found(HTTP);
  expect(await calls(page, "accept_http", "join_hive")).toEqual([
    ["accept_http", { hive: "home", address }],
    ["join_hive", { hub: address, address, hive: "home" }],
  ]);
  await expect(setup(page).locator(".chip")).toHaveText([
    "Chosen",
    "Not on the hub",
    "Not encrypted",
  ]);
  await expect(setup(page).locator("#chosen-address")).toHaveText(HTTP);
  await expect(setup(page).locator("#chosen-work")).toHaveText("5 open tasks");
  await expect(setup(page).getByRole("checkbox")).toHaveCount(0);
  await expect(setup(page).getByRole("button", { name: "Start", exact: true })).toBeEnabled();
});

test("an http address that was accepted is not asked about again", async ({ page }) => {
  await open(page, state(null), { find_hive: found(HTTP, { accepted: true, joined: true }) });
  await lookUp(page, HTTP);
  await expect(section(page).getByRole("button", { name: "Work for home" })).toBeEnabled();
  await expect(section(page).getByRole("checkbox")).toHaveCount(0);
});

test("an acceptance that cannot be saved joins nothing and says why", async ({ page }) => {
  await open(page, state(null), { find_hive: found(HTTP), accept_http: "the disk is full" });
  await lookUp(page, HTTP);
  await section(page).getByLabel(accept).check();
  await joinButton(page).click();
  await expect(section(page).locator("#address-note")).toHaveText(
    "Could not save that you accept this connection: the disk is full",
  );
  await expect(joinButton(page)).toBeEnabled();
  expect(await calls(page, "join_hive")).toEqual([]);
});

test("an address that cannot be used, and a join that fails, are said there", async ({ page }) => {
  await open(page, state(null), { find_hive: LOCALHOST });
  await lookUp(page, "http://localhost:3001");
  await expect(section(page).locator("#address-note")).toHaveText(LOCALHOST);
  await expect(section(page).locator("#found")).toBeEmpty();

  await answer(page, "find_hive", found(HTTPS));
  await answer(page, "join_hive", "the hive is full");
  await lookUp(page, HTTPS);
  await joinButton(page).click();
  await expect(section(page).locator("#address-note")).toHaveText(
    "Could not join home: the hive is full",
  );
  await expect(joinButton(page)).toBeFocused();
  await expect(page.getByRole("status")).toBeEmpty();

  // Another address is typed, and Cancel: what was found goes.
  await section(page).getByLabel("Address").pressSequentially("x");
  await expect(joinButton(page)).toHaveCount(0);
  await lookUp(page, HTTPS);
  await section(page).getByRole("button", { name: "Cancel" }).click();
  await expect(joinButton(page)).toHaveCount(0);
  await expect(section(page).getByLabel("Address")).toBeFocused();
});

test("Start waits for the box of an http hive added outside Forager", async ({ page }) => {
  await open(page, outside, {
    find_hive: found(HTTP, { joined: true }),
    start_contributing: "stopped by the test",
  });
  const start = setup(page).getByRole("button", { name: "Start", exact: true });
  await expect(setup(page)).toContainText("This connection is not encrypted");
  await expect(setup(page).locator(".chip")).toHaveText(["Chosen", "Not on the hub"]);
  await expect(setup(page).locator("#start-why")).toHaveText(
    "Tick the box above to accept the unencrypted connection first.",
  );
  await expect(start).toBeDisabled();

  await setup(page).getByLabel(accept).check();
  await start.click();
  await expect(page.getByRole("status")).toHaveText(/stopped by the test$/);
  const saved = await calls(page, "accept_http", "set_relay_model", "start_contributing");
  expect(saved.map(([command]) => command)).toEqual([
    "accept_http",
    "set_relay_model",
    "start_contributing",
  ]);
  expect(saved[0][1]).toEqual({ hive: "home", address: home.hub_url });
  await expect(setup(page).locator(".chip").last()).toHaveText("Not encrypted");
});

for (const colorScheme of ["light", "dark"] as const)
  for (const [name, first] of [
    ["found", state(null)],
    ["before Start", outside],
  ] as const)
    test(`${colorScheme}: the warning ${name} fits the smallest window and is accessible`, async ({
      page,
    }) => {
      await page.emulateMedia({ colorScheme });
      await page.setViewportSize({ width: 600, height: 500 });
      const long = "a-long-name-without-a-space".repeat(2);
      const address = `http://${long}.example/${long}`;
      const taken = { name: `${long}-2`, name_taken: long };
      await open(page, first, { find_hive: found(address, taken) });
      const part = name === "found" ? section(page) : setup(page);
      if (name === "found") await lookUp(page, address);
      await expect(part.getByLabel(accept)).toBeVisible();
      const wide = await page.evaluate(() =>
        [
          document.documentElement,
          ...document.querySelectorAll("#found *, #setup .card, #setup .card > *"),
        ]
          .filter(
            (el) => el.scrollWidth > el.clientWidth && getComputedStyle(el).display !== "inline",
          )
          .map((el) => `${el.tagName}.${el.className}`),
      );
      expect(wide).toEqual([]);
      for (const control of await part.locator("button:visible, input:visible").all()) {
        const box = await control.boundingBox();
        expect(box && box.x >= 0 && box.x + box.width <= 600).toBe(true);
      }
      expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
    });
