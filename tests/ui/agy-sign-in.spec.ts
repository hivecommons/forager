import { expect, test } from "./scripted-service.ts";
import type { Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

// The Status page while the relay runs agy and waits for its Google sign-in.

const relay = { hive_name: "Bees", status: "draining", isolation: "podman", version: "6.0.0" };
const waiting = {
  mode: "NeedsAttention",
  reason: { AgySignInNeeded: { action: "Follow the steps on the Status page" } },
  relay,
  task: null,
  quota: null,
  hive: { hub_url: "https://bees.example", hive_name: "Bees" },
  quota_reserve_percent: 20,
  tool: "agy",
  relay_model: { model: "gemini-helium-high", effort: "high" },
};
const ready = { ...waiting, mode: "Idle", reason: null, relay: { ...relay, status: "idle" } };

// The page with a scripted service. `clipboard` is what writing to the
// clipboard does; what was written is in `window.copied`.
const open = async (page: Page, state: object, clipboard: "works" | "fails" = "works") => {
  await page.addInitScript(
    ({ state, clipboard }) => {
      let hear: (event: { payload: unknown }) => void = () => {};
      Object.defineProperty(navigator, "clipboard", {
        value: {
          async writeText(text: string) {
            if (clipboard === "fails") throw new Error("not allowed");
            Object.assign(window, { copied: text });
          },
        },
      });
      Object.assign(window, {
        send: (payload: unknown) => hear({ payload }),
        foragerTest: {
          core: {
            async invoke(command: string) {
              if (command === "get_state") return state;
              throw new Error(`The test has no answer for ${command}`);
            },
          },
          event: {
            async listen(event: string, handler: typeof hear) {
              if (event === "forager://state") hear = handler;
              return () => {};
            },
          },
        },
      });
    },
    { state, clipboard },
  );
  await page.goto("/simple-view");
};

const send = (page: Page, state: object) =>
  page.evaluate((state) => (window as unknown as { send(s: unknown): void }).send(state), state);
const help = (page: Page) => page.getByRole("region", { name: "Sign in to agy", exact: true });
const COMMAND = "podman exec -it hive-contributor-bees tmux attach -t contributor";

test("the steps are there while agy waits for its sign-in, and only then", async ({ page }) => {
  await open(page, waiting);
  await expect(page.getByRole("heading", { name: "Needs attention" })).toBeVisible();
  // The steps are right below, so the line does not send anybody to them.
  await expect(page.locator("#why")).toHaveText(
    "Waiting for agy: its sign-in, or its first usage reading.",
  );
  await expect(help(page)).toBeVisible();
  await expect(help(page).locator("code")).toHaveText(COMMAND);
  await expect(help(page)).toContainText(
    "hold Ctrl and press B, let go of both, then press the d key alone, without Shift",
  );
  await expect(help(page).locator("li").first()).toContainText(
    "It opens agy in the relay's container: you sign in to Google there, once for each relay that uses agy. A sign-in to agy on the computer itself does not count.",
  );
  await expect(page.locator("#tool-card")).toContainText("agy");

  await send(page, ready);
  await expect(help(page)).toBeHidden();
  // Google ended the sign-in: the same steps again.
  await send(page, waiting);
  await expect(help(page)).toBeVisible();
});

test("the card first says that somebody who is signed in only has to wait", async ({ page }) => {
  await open(page, waiting);
  const first = help(page).locator("h2 + *");
  await expect(first).toHaveText(
    "Already signed in here? Then there is nothing to do: Forager waits for agy's first usage reading, which can take about six minutes.",
  );
});

test("the command names Docker when the relay runs in Docker", async ({ page }) => {
  await open(page, { ...waiting, relay: { ...relay, isolation: "docker" } });
  await expect(help(page).locator("code")).toHaveText(COMMAND.replace("podman", "docker"));
});

test("Copy copies the command", async ({ page }) => {
  await open(page, waiting);
  await help(page).getByRole("button", { name: "Copy" }).click();
  await expect(page.locator("#copy-status")).toHaveText("Copied.");
  expect(await page.evaluate(() => (window as unknown as { copied: string }).copied)).toBe(COMMAND);
});

test("Copy selects the command when the clipboard cannot be written", async ({ page }) => {
  await open(page, waiting, "fails");
  await help(page).getByRole("button", { name: "Copy" }).click();
  await expect(page.locator("#copy-status")).toHaveText(
    "The command is selected: press Ctrl+C to copy it.",
  );
  expect(await page.evaluate(() => String(window.getSelection()))).toBe(COMMAND);
});

for (const colorScheme of ["light", "dark"] as const)
  test(`the steps fit the window and are accessible, ${colorScheme}`, async ({ page }) => {
    await page.emulateMedia({ colorScheme });
    for (const size of [
      { width: 800, height: 600 },
      { width: 600, height: 500 },
    ]) {
      await page.setViewportSize(size);
      await open(page, waiting);
      await expect(help(page)).toBeVisible();
      const wide = await page.evaluate(() =>
        [document.documentElement, ...document.querySelectorAll("main, #agy-sign-in, #agy-command")]
          .filter((el) => el.scrollWidth > el.clientWidth)
          .map((el) => el.id || el.tagName),
      );
      expect(wide).toEqual([]);
      const { violations } = await new AxeBuilder({ page }).analyze();
      expect(violations.map((violation) => violation.id)).toEqual([]);
    }
  });

const why = (page: Page) => page.locator("#why");

test("agy that is not signed in has the steps, and says what to do after them", async ({
  page,
}) => {
  const action = "Follow the steps on the Status page";
  await open(page, { ...waiting, reason: { AgyNotSignedIn: { action } } });
  await expect(page.getByRole("heading", { name: "Needs attention" })).toBeVisible();
  await expect(why(page)).toHaveText(
    "agy is not signed in. The relay takes no tasks until you sign in.",
  );
  await expect(help(page).locator("code")).toHaveText(COMMAND);
  await expect(help(page).locator("p:visible").first()).toHaveText(
    "After the sign-in, agy's first usage reading can take about six minutes. Then the relay takes tasks.",
  );
  // An older hivectl does not say which it is.
  await send(page, waiting);
  await expect(help(page).locator("p:visible").first()).toContainText("Already signed in here?");
});

test("the wait for agy's first reading and a model without one show no steps", async ({ page }) => {
  await open(page, {
    ...waiting,
    mode: "Idle",
    reason: { FirstReadingAwaited: { action: "There is nothing to do" } },
  });
  await expect(page.getByRole("heading", { name: "Idle" })).toBeVisible();
  await expect(why(page)).toHaveText(
    "Waiting for agy's first usage reading, which can take about six minutes. There is nothing to do.",
  );
  await expect(help(page)).toBeHidden();

  const action = "Choose a Gemini model for this relay";
  await send(page, { ...waiting, reason: { ModelUsageUnreadable: { action } } });
  await expect(page.getByRole("heading", { name: "Needs attention" })).toBeVisible();
  await expect(why(page)).toHaveText(
    "Forager cannot read how much of this model's usage is left, so the relay takes no tasks. Choose a Gemini model for this relay.",
  );
  await expect(help(page)).toBeHidden();
});
