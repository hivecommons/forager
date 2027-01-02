import { expect, test } from "./scripted-service.ts";
import type { Page } from "@playwright/test";
import { keepsTheKeyboard } from "./dialog-keyboard";

// What a Claude Code sign-in that failed or was cancelled leaves on the
// Welcome page. It can have worked all the same, so the checks run again.

interface Script {
  calls: string[];
  // What the next checks find, and what lets them answer.
  claude: unknown;
  answer(): void;
  askForCode(): void;
  fail(error: string): void;
}

// The page Claude Code's sign-in happens on, as the server hands it to the
// ask for the code.
const CLAUDE_PAGE = "https://claude.ai/oauth/authorize?state=fixture";

const SIGNED_OUT = { Missing: { fix: "Sign in to Claude Code." } };

async function open(page: Page): Promise<void> {
  await page.addInitScript(
    ({ claude, claudePage }) => {
      const script: Script = {
        calls: [],
        claude,
        answer: () => {},
        askForCode: () => {},
        fail: () => {},
      };
      const checks = () => ({
        container_runtime: "Ok",
        hivectl: "Ok",
        github_signin: "Ok",
        claude_signin: script.claude,
        github_browser_signin: true,
        claude_browser_signin: true,
        hivectl_download: false,
      });
      Object.assign(window, {
        script,
        foragerTest: {
          core: {
            Channel: class {
              constructor(onmessage: (message: unknown) => void) {
                script.askForCode = () =>
                  onmessage({ event: "need_code", prompt_id: 3, url: claudePage });
              }
              close() {
                script.askForCode = () => {};
              }
            },
            async invoke(command: string) {
              script.calls.push(command);
              switch (command) {
                case "get_state":
                  return { mode: "Idle", reason: null, hive: null, relay: null, tool: "claude" };
                case "run_setup_checks_cmd":
                  // The first ones, on opening the page, answer at once.
                  if (script.calls.filter((call) => call === command).length > 1)
                    await new Promise<void>((resolve) => (script.answer = resolve));
                  return checks();
                case "sign_in_claude_code":
                  return new Promise((_, reject) => (script.fail = reject));
                case "submit_claude_code":
                  return script.fail("Claude Code sign-in was canceled.");
                default:
                  throw new Error(`The test has no answer for ${command}`);
              }
            },
          },
          event: { listen: async () => () => {} },
        },
      });
    },
    { claude: SIGNED_OUT, claudePage: CLAUDE_PAGE },
  );
  await page.goto("/first-run");
  await page.getByRole("button", { name: "Sign in to Claude Code" }).click();
  await script(page, (app) => app.askForCode());
  await expect(dialog(page)).toBeVisible();
  // The ask for the code links the page it is on, so a computer whose opener
  // finds no browser is no bar to finishing the sign-in.
  await expect(dialog(page).getByRole("link", { name: "Open the sign-in page" })).toHaveAttribute(
    "href",
    CLAUDE_PAGE,
  );
}

const script = (page: Page, run: (script: Script) => void) =>
  page.evaluate(`(${run})(window.script)`);
const calls = (page: Page, command: string) =>
  page.evaluate(
    (command) =>
      (window as unknown as { script: Script }).script.calls.filter((call) => call === command)
        .length,
    command,
  );
const dialog = (page: Page) => page.getByRole("dialog", { name: "Finish Claude Code sign-in" });
const claude = (page: Page) => page.locator("#check-claude-code");
const checksAgain = (page: Page) =>
  expect.poll(() => calls(page, "run_setup_checks_cmd"), "how often the checks ran").toBe(2);

test("a sign-in that worked although its time was over shows as signed in", async ({ page }) => {
  await open(page);
  await script(page, (app) => {
    app.claude = "Ok";
    app.fail("Claude Code sign-in timed out. Start sign-in again.");
  });

  await checksAgain(page);
  // Nothing waits for a code any more, also while the checks run.
  await expect(dialog(page)).toBeHidden();
  await script(page, (app) => app.answer());
  await expect(claude(page).locator(".check-status")).toHaveText("Signed in");
  await expect(page.getByRole("button", { name: "Continue" })).toBeEnabled();
  await expect(page.getByRole("status")).toHaveText("");
  expect(await calls(page, "submit_claude_code")).toBe(0);
});

test("a cancelled sign-in keeps its message while the checks run again", async ({ page }) => {
  await open(page);
  await dialog(page).getByRole("button", { name: "Cancel" }).click();

  await checksAgain(page);
  await script(page, (app) => app.answer());
  await expect(claude(page).locator(".check-status")).toHaveText("Do this now");
  await expect(page.getByRole("status")).toHaveText("Claude Code sign-in was canceled.");
  await expect(page.getByRole("button", { name: "Continue" })).toBeDisabled();
  await expect(page.getByRole("button", { name: "Sign in to Claude Code" })).toBeFocused();
});

// The link to the sign-in page opens it in a tab of its own: the box the code
// is pasted into lives in the tab that began the sign-in, and both stay in
// reach, also on a computer whose opener found no browser.
test("the sign-in page opens in a new tab, and the box for the code stays", async ({ page }) => {
  await open(page);
  // The sign-in page itself is not fetched: only where the link opened is
  // checked.
  await page.context().route(
    (url) => url.href === CLAUDE_PAGE,
    (route) => route.fulfill({ contentType: "text/html", body: "" }),
  );
  const newTab = page.waitForEvent("popup");
  await dialog(page).getByRole("link", { name: "Open the sign-in page" }).click();
  const tab = await newTab;
  await expect(tab).toHaveURL(/claude\.ai\/oauth\/authorize\?state=fixture/);
  expect(page.context().pages()).toHaveLength(2);
  await expect(page).toHaveURL(/first-run/);
  await expect(dialog(page)).toBeVisible();
  await expect(
    dialog(page).getByLabel("Paste the sign-in code from Claude in your browser."),
  ).toBeVisible();
});

test("the code dialog keeps the keyboard inside it, and Escape cancels the sign-in", async ({
  page,
}) => {
  await open(page);
  await keepsTheKeyboard(page, dialog(page));

  await page.keyboard.press("Escape");
  await expect(dialog(page)).toBeHidden();
  await checksAgain(page);
  await script(page, (app) => app.answer());
  await expect(page.getByRole("status")).toHaveText("Claude Code sign-in was canceled.");
  await expect(page.getByRole("button", { name: "Sign in to Claude Code" })).toBeFocused();
});
