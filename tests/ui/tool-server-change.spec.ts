import { expect, test } from "./scripted-service.ts";
import type { Page } from "@playwright/test";

// The address and the API key of the contributor's own server in Preferences:
// what happens to the key when the address changes, and a click on a button of
// the key while the address is still being saved.

const KEY = "made-up-key-0123456789";
const NAME = "ANTHROPIC_API_KEY";
const CHANGED = "The address changed before the key was saved. Enter the key for the new server.";
const state = {
  mode: "Idle",
  reason: null,
  relay: null,
  task: null,
  quota: null,
  hive: { hub_url: "https://bees.example", hive_name: "bees" },
  quota_reserve_percent: 20,
  tool: "litellm",
  task_limit: 3,
  relay_model: { model: "team-model", effort: "high" },
  relay_role: null,
  setup: { consent: "Ok" },
};
const withKey = {
  ...state,
  tool_addresses: { litellm: "https://ai.example" },
  tool_keys: { litellm: [NAME] },
};

// Preferences with a scripted service that removes the key with the server it
// is for, the way the real one does. With `slow` it answers a new address only
// after `answer()`. The calls that change something are in `window.saves`.
const open = async (page: Page, state: object, { slow = false, refuse = "" } = {}) => {
  await page.setViewportSize({ width: 600, height: 500 });
  await page.addInitScript(
    ({ state, slow, refuse, CHANGED }) => {
      let now: Record<string, any> = { ...state };
      const saves: unknown[] = [];
      const origin = (address?: string) => (address ? new URL(address).origin : "");
      let answer = () => {};
      const answered = slow ? new Promise<void>((done) => (answer = done)) : Promise.resolve();
      const invoke = async (command: string, args: Record<string, string> = {}) => {
        switch (command) {
          case "get_state":
            return now;
          case "set_tool_address": {
            saves.push([command, args.address]);
            await answered;
            if (refuse) throw refuse;
            const old = now.tool_addresses?.litellm;
            const origin = args.address && new URL(args.address).origin;
            const stays = !old || origin === new URL(old).origin;
            return (now = {
              ...now,
              tool_addresses: args.address ? { litellm: args.address } : {},
              tool_keys: stays ? now.tool_keys : {},
            });
          }
          case "set_tool_key":
            saves.push([command, args.key]);
            if (origin(args.address) !== origin(now.tool_addresses?.litellm))
              throw `${CHANGED} (TOOL_KEY)`;
            return (now = { ...now, tool_keys: { litellm: [args.name] } });
          case "remove_tool_key":
            saves.push([command]);
            return (now = { ...now, tool_keys: {} });
          case "offered_models":
            return { models: [], all_answered: true };
          default:
            return null;
        }
      };
      Object.assign(window, {
        saves,
        answer: () => answer(),
        foragerTest: {
          core: {
            Channel: class {
              close() {}
            },
            invoke,
          },
          event: { listen: async () => () => {} },
        },
      });
    },
    { state, slow, refuse, CHANGED },
  );
  await page.goto("/preferences");
  await expect(page.locator("#tool-address-row")).toBeVisible();
};

const key = (page: Page) => page.getByLabel("API key", { exact: true });
const address = (page: Page) => page.getByLabel("Address", { exact: true });
const save = (page: Page) => page.getByRole("button", { name: "Save the API key" });
const remove = (page: Page) => page.getByRole("button", { name: "Remove the API key" });
const said = (page: Page) => page.locator("#tool-key-status");
const saves = (page: Page) =>
  page.evaluate(() => (window as unknown as { saves: unknown[] }).saves);
const answer = (page: Page) =>
  page.evaluate(() => (window as unknown as { answer(): void }).answer());

test("the page says that the key of another server was removed", async ({ page }) => {
  await open(page, withKey);
  await address(page).fill("https://ai.example/team");
  await address(page).press("Enter");
  await expect(page.locator("#tool-address-status")).toHaveText("Saved. The next start uses it.");
  await expect(remove(page)).toBeVisible();
  await expect(said(page)).toHaveText("");

  await address(page).fill("https://other.example");
  await address(page).press("Enter");
  await expect(said(page)).toHaveText(
    "The saved API key was removed, because it was for another server. Enter the key for this one.",
  );
  await expect(page.locator("#tool-address-status")).toHaveText("Saved. The next start uses it.");
  await expect(remove(page)).toBeHidden();
  const wide = await page.evaluate(() => {
    const main = document.querySelector("main") as HTMLElement;
    return main.scrollWidth - main.clientWidth;
  });
  expect(wide).toBe(0);

  await key(page).fill(KEY);
  await save(page).click();
  await expect(said(page)).toHaveText("The next start uses it.");
  await address(page).fill("");
  await address(page).press("Enter");
  await expect(said(page)).toHaveText(
    "The saved API key was removed too, because it was for that server.",
  );
  await expect(page.locator("#tool-address-status")).toHaveText("Removed.");
  await expect(key(page)).toBeVisible();
});

test("Save of the key waits for the address that is being saved", async ({ page }) => {
  await open(page, state, { slow: true });
  await key(page).fill(KEY);
  await address(page).fill("https://ai.example");
  // The click leaves the address box, which saves the address first.
  await save(page).click();
  await save(page).click();
  expect(await saves(page)).toEqual([["set_tool_address", "https://ai.example"]]);
  await answer(page);
  await expect(said(page)).toHaveText("The next start uses it.");
  expect(await saves(page)).toEqual([
    ["set_tool_address", "https://ai.example"],
    ["set_tool_key", KEY],
  ]);
});

test("a key is not saved for another server than it was entered for", async ({ page }) => {
  await open(page, state, { slow: true });
  await address(page).fill("https://ai.example");
  await key(page).fill(KEY);
  await save(page).click();
  // Another server is entered while the address of the first is being saved.
  await address(page).fill("https://other.example");
  await address(page).press("Tab");
  await answer(page);
  await expect(said(page)).toHaveText(`Could not save the key: ${CHANGED}`);
  await expect(address(page)).toHaveValue("https://other.example");
  // The key of the new server is.
  await key(page).fill(KEY);
  await save(page).click();
  await expect(said(page)).toHaveText("The next start uses it.");
});

test("a key is not saved for a server whose address was refused", async ({ page }) => {
  await open(page, state, { slow: true, refuse: "Leave out the password (TOOL_KEY)" });
  await key(page).fill(KEY);
  await address(page).fill("https://me:made-up@ai.example");
  await save(page).click();
  await answer(page);
  await expect(page.locator("#tool-address-status")).toContainText("Could not save the address");
  await expect(key(page)).toHaveValue(KEY);
  expect(await saves(page)).toHaveLength(1);
  // The address box has the saved address again, so a second click is for that.
  await save(page).click();
  await expect(said(page)).toHaveText("The next start uses it.");
});

test("Remove waits for the address too, and has nothing left to do", async ({ page }) => {
  await open(page, withKey, { slow: true });
  await address(page).fill("https://other.example");
  await remove(page).click();
  await expect(page.locator("#tool-address-status")).toContainText("Saving…");
  await answer(page);
  await expect(said(page)).toContainText("because it was for another server");
  await expect(key(page)).toBeVisible();
  expect(await saves(page)).toEqual([["set_tool_address", "https://other.example"]]);
});
