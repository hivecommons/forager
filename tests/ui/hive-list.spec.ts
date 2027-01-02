import { expect, test } from "./scripted-service.ts";
import type { Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

// The two lists of the Hives page while they load, and the descriptions that
// arrive after the hub's list: one hive that does not answer holds up nothing.

const hub = "https://hub.example";
const hive = (name: string, more: object = {}) => ({
  name,
  title: null,
  description: null as string | null,
  open_work: 3,
  hub_url: `wss://${name.toLowerCase()}.example/contribute`,
  org: null,
  repository: `example/${name.toLowerCase()}`,
  online: true,
  needs_access: false,
  joined: false,
  ...more,
});
const NAMES = ["Alpha", "Beta", "Gamma", "Delta", "Epsilon", "Zeta", "Eta", "Theta", "Iota"];
const HIVES = NAMES.map((name) => hive(name));
const PROFILE = {
  name: "Alpha",
  hub: "wss://alpha.example/contribute",
  active: true,
  disabled: false,
};
const LOADING = "Loading hives…";
// More than one line of the chosen hive's card.
const LONG = "Works on alpha, its tools and its documentation, one task after another. "
  .repeat(3)
  .trim();

type Scripted = {
  asked: string[];
  said: string[];
  // Answer the newest call of `command`; a text makes it fail.
  answer(command: string, what: unknown): void;
  // Send a description for the newest list asked about, or the one before it.
  describe(index: number, description: string, before: number): void;
};

// The page, with no answer yet from hivectl, the hub or a hive.
const open = async (page: Page, chosen: string | null = null) => {
  await page.addInitScript(
    ({ hub, chosen }) => {
      const asked: string[] = [];
      const said: string[] = [];
      const waiting = new Map<string, { give(what: unknown): void; fail(why: string): void }>();
      const channels: { onmessage(message: unknown): void }[] = [];
      const state = {
        mode: "Idle",
        reason: null,
        relay: null,
        setup: { consent: "Ok" },
        hive: chosen && { hub_url: `wss://${chosen.toLowerCase()}.example`, hive_name: chosen },
      };
      Object.assign(window, {
        asked,
        said,
        answer(command: string, what: unknown) {
          const call = waiting.get(command);
          if (typeof what === "string") call?.fail(what);
          else call?.give(what);
        },
        describe(index: number, description: string, before: number) {
          channels[channels.length - 1 - before].onmessage({ index, description });
        },
        foragerTest: {
          core: {
            Channel: class {
              constructor(public onmessage: (message: unknown) => void) {}
              close() {}
            },
            async invoke(command: string, args: Record<string, unknown>) {
              asked.push(command === "join_hive" ? `join ${args.hive}` : command);
              if (command === "get_state" || command === "join_hive") return state;
              if (command === "default_hub") return hub;
              if (command === "describe_hives") channels.push(args.found as (typeof channels)[0]);
              // Everything else is answered by the test, or never.
              return new Promise((give, fail) => waiting.set(command, { give, fail }));
            },
          },
          event: { listen: async () => () => {} },
        },
      });
      // What a screen reader is given to read out.
      new MutationObserver((changes) => {
        for (const { target } of changes) {
          const element = target instanceof Element ? target : target.parentElement;
          const live = element?.closest("[aria-live], [role=status], [role=alert]");
          if (live?.textContent) said.push(live.textContent);
        }
      }).observe(document, { characterData: true, childList: true, subtree: true });
    },
    { hub, chosen },
  );
  await page.setViewportSize({ width: 800, height: 600 });
  await page.goto("/choose-hive");
  await expect.poll(() => asked(page)).toContain("joined_hives");
};

const asked = (page: Page) => page.evaluate(() => (window as unknown as Scripted).asked);
const count = async (page: Page, command: string) =>
  (await asked(page)).filter((name) => name === command).length;
const answer = async (page: Page, command: string, what: unknown) => {
  await expect.poll(() => count(page, command)).toBeGreaterThan(0);
  await page.evaluate(
    ([command, what]) => {
      (window as unknown as Scripted).answer(command as string, what);
    },
    [command, what] as const,
  );
};
const describeHive = (page: Page, index: number, description: string, before = 0) =>
  page.evaluate(
    ([index, description, before]) => {
      (window as unknown as Scripted).describe(index, description, before);
    },
    [index, description, before] as const,
  );
// The hub has answered with `hives`, and the hives are being asked.
const listed = async (page: Page, hives: object[] = HIVES, times = 1) => {
  await answer(page, "list_hub_hives", hives);
  await expect(page.locator("#hives h3")).toHaveCount(hives.length);
  await expect.poll(() => count(page, "describe_hives")).toBe(times);
};

const hubBox = (page: Page) => page.locator("#hives");
const ownBox = (page: Page) => page.locator("#joined");
const status = (page: Page) => page.getByRole("status");
const line = (page: Page, index: number) => page.locator("#hives .row-desc").nth(index);
// The buttons' places in the page, not in the window: focusing a button of a
// card below the edge of the window scrolls the window to that card, and the
// rows must not be blamed for where the window then is.
const places = (page: Page) =>
  page
    .locator("#hives button")
    .evaluateAll((all) => all.map((b) => b.getBoundingClientRect().y + window.scrollY));

test("both boxes say that they load, and your hives do not wait for the hub", async ({ page }) => {
  await open(page);
  await expect(hubBox(page)).toHaveText(LOADING);
  await expect(ownBox(page)).toHaveText(LOADING);

  await answer(page, "joined_hives", [PROFILE]);
  await expect(ownBox(page).locator("h3")).toHaveText("Alpha");
  await expect(hubBox(page)).toHaveText(LOADING);
  // The window gets the focus while the hub is asked: it still loads.
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  await answer(page, "joined_hives", []);
  await expect(ownBox(page)).toHaveText("None yet.");
  await expect(hubBox(page)).toHaveText(LOADING);

  await listed(page);
  await expect(page.getByText(LOADING)).toHaveCount(0);
  await expect(status(page)).toHaveText("9 hives on this hub.");
  const said = await page.evaluate(() => (window as unknown as Scripted).said);
  expect(said.filter((text) => text.includes("hives"))).toEqual([LOADING, "9 hives on this hub."]);
});

test("the hub's hives do not wait for your own", async ({ page }) => {
  await open(page);
  await listed(page);
  await expect(ownBox(page)).toHaveText(LOADING);
});

test("after a failure neither box says that it loads", async ({ page }) => {
  await open(page);
  await answer(page, "joined_hives", "hivectl failed");
  await expect(ownBox(page)).toHaveText("Could not read your hives from hivectl.");
  await answer(page, "list_hub_hives", "the hub answered 503");
  await expect(status(page)).toHaveText("Could not list the hub's hives: the hub answered 503");
  await expect(hubBox(page)).toHaveText("No hives listed yet.");
  await expect(page.getByText(LOADING)).toHaveCount(0);

  await page.getByRole("button", { name: "Show hives" }).click();
  await expect(hubBox(page)).toHaveText(LOADING);
  await expect.poll(() => count(page, "list_hub_hives")).toBe(2);
  await listed(page);
});

test("a description is put in its row when it arrives, and nothing else changes", async ({
  page,
}) => {
  await open(page);
  await answer(page, "joined_hives", []);
  await listed(page, [HIVES[0], hive("Beta", { description: "Kept from before" }), HIVES[2]]);
  await expect(line(page, 0)).toHaveText("Alpha, example/alpha");
  await expect(line(page, 1)).toHaveText("Kept from before");
  const before = await places(page);
  await page.getByRole("button", { name: "Join Gamma" }).focus();

  // Alpha never answers.
  await describeHive(page, 2, "What gamma works on. ".repeat(9).trim());
  await expect(line(page, 2)).toHaveText(/^What gamma works on\./);
  await expect(line(page, 2)).toHaveAttribute("title", /^What gamma works on\./);
  await describeHive(page, 1, "The owner's own");
  await expect(line(page, 1)).toHaveText("The owner's own");
  await expect(line(page, 0)).toHaveText("Alpha, example/alpha");
  await expect(page.getByRole("button", { name: "Join Gamma" })).toBeFocused();
  expect(await places(page)).toEqual(before);
  await expect(status(page)).toHaveText("3 hives on this hub.");

  // They are still there when the rows are made again.
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  await answer(page, "joined_hives", [PROFILE]);
  await expect(hubBox(page).getByRole("button", { name: "Work for Alpha" })).toBeVisible();
  await expect(line(page, 1)).toHaveText("The owner's own");
});

test("a press on a button counts when a description arrives during it", async ({ page }) => {
  await open(page, "Alpha");
  await answer(page, "joined_hives", [PROFILE]);
  await listed(page);
  const button = page.getByRole("button", { name: "Join Delta" });
  await button.hover();
  const box = await button.boundingBox();
  await page.mouse.down();
  await describeHive(page, 3, "What delta works on");
  // The chosen hive's card, above the list, gets more lines.
  await describeHive(page, 0, LONG);
  await expect(page.locator("#chosen-description")).toHaveText(LONG);
  expect((await button.boundingBox())?.y).toBeCloseTo(box?.y ?? 0, 0);
  await page.mouse.up();
  await expect.poll(() => asked(page)).toContain("join Delta");
});

test("a description for an earlier hub's list is dropped", async ({ page }) => {
  await open(page);
  await answer(page, "joined_hives", []);
  await listed(page);
  await page.getByLabel("Hub", { exact: true }).fill("https://other.example");
  await page.getByRole("button", { name: "Show hives" }).click();
  await expect.poll(() => count(page, "list_hub_hives")).toBe(2);
  await listed(page, [hive("Omega"), hive("Psi")], 2);

  await describeHive(page, 0, "What alpha works on", 1);
  await describeHive(page, 8, "What iota works on", 1);
  await describeHive(page, 1, "What psi works on");
  await expect(line(page, 1)).toHaveText("What psi works on");
  await expect(line(page, 0)).toHaveText("Omega, example/omega");
});

for (const colorScheme of ["light", "dark"] as const) {
  test(`the loading boxes are accessible, ${colorScheme}`, async ({ page }) => {
    await page.emulateMedia({ colorScheme });
    await open(page, "Alpha");
    await expect(hubBox(page)).toHaveText(LOADING);
    await expect(ownBox(page)).toHaveText(LOADING);
    const { violations } = await new AxeBuilder({ page }).analyze();
    expect(violations.map((v) => v.id)).toEqual([]);
  });
}
