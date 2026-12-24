import { expect, test } from "@playwright/test";
import type { Page } from "@playwright/test";

// Opens "Choose a hive" on a scripted service: the hive Alpha is chosen and a
// model and effort are saved for it, so Start can be pressed. A save of the
// role or of the share to keep, and the hive's answer about another effort,
// wait until the test calls `answer` or `refuse`. As the real service does,
// it sends its state to the window after a save, and answers then.
async function open(page: Page): Promise<void> {
  await page.addInitScript(() => {
    const hub = "https://hub.example";
    let state: Record<string, unknown> = {
      mode: "Idle",
      reason: null,
      relay: null,
      quota: null,
      quota_reserve_percent: 20,
      relay_model: { model: "claude-opus-5-5", effort: "high" },
      setup: { consent: "Ok" },
      hive: { hub_url: hub, hive_name: "Alpha" },
    };
    // More names than fit on one line.
    const models = [3, 4, 5].flatMap((n) => [`claude-opus-${n}-5`, `claude-sonnet-${n}-5`]);
    const calls: string[] = [];
    const handlers: ((event: { payload: unknown }) => void)[] = [];
    let waiting: { answer: () => void; refuse: () => void }[] = [];
    const wait = () =>
      new Promise<void>((resolve, reject) => {
        waiting.push({
          answer: resolve,
          refuse: () => reject("the disk is full (command_failed)"),
        });
      });
    const settle = (how: "answer" | "refuse") => {
      const now = waiting;
      waiting = [];
      for (const call of now) call[how]();
    };
    const saved = async (change: Record<string, unknown>) => {
      await wait();
      state = { ...state, ...change };
      for (const handler of handlers) handler({ payload: state });
      return state;
    };
    const hives = ["Alpha", "Beta", "Gamma", "Delta"].map((name) => ({
      name,
      description: null,
      open_work: 3,
      hub_url: `${hub}/${name}`,
      joined: name === "Alpha",
    }));
    Object.assign(window, {
      calls,
      waiting: () => waiting.length,
      answer: () => settle("answer"),
      refuse: () => settle("refuse"),
      __TAURI__: {
        core: {
          async invoke(
            command: string,
            args: { effort: string; role: string | null; quotaReservePercent: number },
          ) {
            switch (command) {
              case "get_state":
                return state;
              case "default_hub":
                return hub;
              case "list_hub_hives":
                return hives;
              case "joined_hives":
                return [{ name: "Alpha", hub: `${hub}/Alpha`, active: true, disabled: false }];
              case "offered_models":
                return { models: ["claude-opus-5-5"], all_answered: true };
              case "check_hive_rules":
                if (args.effort !== "high") await wait();
                return { can_start: true, why: null, accepted_models: models, min_effort: null };
              case "set_relay_role":
                calls.push(`role ${args.role}`);
                return saved({ relay_role: args.role });
              case "update_settings":
                calls.push(`keep ${args.quotaReservePercent}`);
                return saved({ quota_reserve_percent: args.quotaReservePercent });
              case "set_relay_model":
                calls.push(`effort ${args.effort}`);
                return state;
              case "start_contributing":
                calls.push("start");
                // Never answered, so the page stays open for the test to read.
                return new Promise(() => {});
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
  });
  await page.goto("/choose-hive.html");
  await expect(startButton(page)).toBeEnabled();
  await expect(page.locator("#hives h3")).toHaveCount(4);
}

type Service = {
  calls: string[];
  waiting: () => number;
  answer: () => void;
  refuse: () => void;
};
const startButton = (page: Page) => page.getByRole("button", { name: "Start", exact: true });
const calls = (page: Page) => page.evaluate(() => (window as unknown as Service).calls);
const waiting = (page: Page) => page.evaluate(() => (window as unknown as Service).waiting());
const answer = (page: Page) => page.evaluate(() => (window as unknown as Service).answer());
const refuse = (page: Page) => page.evaluate(() => (window as unknown as Service).refuse());

// Where Start is in the window.
const place = async (page: Page) => (await startButton(page).boundingBox())!;

// Moves the mouse to the middle of Start and presses its button, without
// letting go. Returns where Start was.
async function pressStart(page: Page): Promise<{ y: number }> {
  await startButton(page).evaluate((button) => button.scrollIntoView({ block: "center" }));
  const box = await place(page);
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await page.mouse.down();
  return box;
}

const role = (page: Page) => page.getByLabel("Agent role (optional)");

// The default window, the smallest one, and one so tall that Start is seen
// without scrolling.
const sizes = [
  { width: 800, height: 600 },
  { width: 600, height: 500 },
  { width: 800, height: 1100 },
];

for (const size of sizes) {
  test(`a click on Start counts when the role is saved during it, at ${size.width}x${size.height}`, async ({
    page,
  }) => {
    await page.setViewportSize(size);
    await open(page);
    expect(await page.evaluate(() => window.scrollY)).toBe(0);
    await role(page).fill("reviewer");
    const pressed = await pressStart(page);
    // Pressing Start left the box, which saves the role.
    await expect.poll(() => calls(page)).toEqual(["role reviewer"]);
    await answer(page);
    await expect(page.locator("#role-status")).toContainText('the role "reviewer"');
    await page.mouse.up();

    await expect.poll(() => calls(page)).toEqual(["role reviewer", "effort high", "start"]);
    expect(Math.abs((await place(page)).y - pressed.y)).toBeLessThanOrEqual(1);
  });
}

test("a click on Start tries a role again that could not be saved during it", async ({ page }) => {
  await page.setViewportSize(sizes[0]);
  await open(page);
  await role(page).fill("reviewer");
  await pressStart(page);
  await expect.poll(() => calls(page)).toEqual(["role reviewer"]);
  await refuse(page);
  await expect(page.locator("#role-status")).toHaveText(
    "Could not save the role: the disk is full",
  );
  await page.mouse.up();

  // Start saves the role itself, and does not go on without it.
  await expect.poll(() => calls(page)).toEqual(["role reviewer", "role reviewer"]);
  await refuse(page);
  await expect(startButton(page)).toBeEnabled();
  expect(await calls(page)).not.toContain("start");
});

test("a click on Start counts when the share to keep is saved during it", async ({ page }) => {
  await page.setViewportSize(sizes[0]);
  await open(page);
  await page.getByLabel("Keep for myself").selectOption("40%");
  const pressed = await pressStart(page);
  await answer(page);
  await expect(page.locator("#reserve-status")).toContainText("40%");
  await page.mouse.up();

  await expect.poll(() => calls(page)).toEqual(["keep 40", "effort high", "start"]);
  expect(Math.abs((await place(page)).y - pressed.y)).toBeLessThanOrEqual(1);
});

test("Start waits for the share to keep, and does not go on when it is not saved", async ({
  page,
}) => {
  await page.setViewportSize(sizes[1]);
  await open(page);
  await page.getByLabel("Keep for myself").selectOption("40%");
  await startButton(page).click();
  await expect(startButton(page)).toBeDisabled();
  expect(await calls(page)).toEqual(["keep 40"]);
  await refuse(page);

  const why = page.locator("#reserve-status");
  await expect(why).toHaveText("Could not save what to keep for yourself: the disk is full");
  await expect(why).toBeInViewport({ ratio: 0.9 });
  await expect(startButton(page)).toBeEnabled();
  expect(await calls(page)).toEqual(["keep 40"]);

  // The box shows the saved share again, and Start goes on with that.
  await expect(page.getByLabel("Keep for myself")).toHaveValue("20");
  await startButton(page).click();
  await expect.poll(() => calls(page)).toEqual(["keep 40", "effort high", "start"]);
});

test("Start stays in its place while the hive is asked about another effort", async ({ page }) => {
  await page.setViewportSize(sizes[0]);
  await open(page);
  await startButton(page).evaluate((button) => button.scrollIntoView({ block: "end" }));
  // Using the list may scroll the page to it: Start is still in the window.
  await page.getByLabel("Effort").focus();
  await expect(startButton(page)).toBeInViewport({ ratio: 1 });
  const before = (await place(page)).y;
  await page.getByLabel("Effort").selectOption("max");

  // Until the answer is there Start is off, and a line above it says why.
  await expect(startButton(page)).toBeDisabled();
  await expect(page.locator("#start-why")).not.toHaveText("");
  expect(Math.abs((await place(page)).y - before)).toBeLessThanOrEqual(1);
  await answer(page);
  await expect(startButton(page)).toBeEnabled();
  expect(Math.abs((await place(page)).y - before)).toBeLessThanOrEqual(1);

  await startButton(page).click();
  await expect.poll(() => calls(page)).toEqual(["effort max", "start"]);
});

test("with the keyboard, Start stays in its place and takes a role that is still being saved", async ({
  page,
}) => {
  await page.setViewportSize(sizes[1]);
  await open(page);
  await role(page).fill("scanner");
  await page.keyboard.press("Tab");
  await expect(startButton(page)).toBeFocused();
  await startButton(page).evaluate((button) => button.scrollIntoView({ block: "center" }));
  const before = (await place(page)).y;
  await answer(page);
  await expect(page.locator("#role-status")).toContainText('the role "scanner"');
  expect(Math.abs((await place(page)).y - before)).toBeLessThanOrEqual(1);

  await role(page).fill("reviewer");
  await page.keyboard.press("Tab");
  await page.keyboard.press("Enter");
  // The save made on leaving the box, and the one Start makes.
  await expect.poll(() => waiting(page)).toBe(2);
  expect(await calls(page)).not.toContain("start");
  await answer(page);
  await expect
    .poll(() => calls(page))
    .toEqual(["role scanner", "role reviewer", "role reviewer", "effort high", "start"]);
});
