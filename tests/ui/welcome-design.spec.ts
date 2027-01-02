import { expect, test } from "./scripted-service.ts";
import type { Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

// The look of the Welcome page (ui/first-run.html): the check list and the
// action bar of ui/app.css, in both colour schemes, in the window as
// the standard test viewport opens it and at its smallest size.

const WINDOW = { width: 800, height: 600 };
const SMALLEST = { width: 600, height: 500 };

const SCHEMES = ["light", "dark"] as const;
type Scheme = (typeof SCHEMES)[number];

// The page colour ui/app.css sets in each scheme.
const PAGE_COLOUR: Record<Scheme, string> = {
  light: "rgb(247, 248, 250)",
  dark: "rgb(8, 11, 15)",
};

const missing = (fix: string) => ({ Missing: { fix } });

const passed = {
  container_runtime: "Ok",
  hivectl: "Ok",
  github_signin: "Ok",
  claude_signin: "Ok",
  github_browser_signin: true,
  claude_browser_signin: true,
};
const githubSignedOut = {
  ...passed,
  github_signin: missing("Sign in to GitHub in your browser."),
};
const claudeSignedOut = {
  ...passed,
  claude_signin: missing("Sign in to Claude Code in your browser."),
};
// Every check fails, and each fix is a long one that the setup checks sends.
const allFailing = {
  container_runtime: missing(
    "Podman cannot run containers for your user: it has no subordinate user and group IDs. Add them to /etc/subuid and /etc/subgid (see https://github.com/containers/podman/blob/main/docs/tutorials/rootless_tutorial.md), run podman system migrate, then recheck.",
  ),
  hivectl: missing("Install hivectl. Then press Recheck setup."),
  github_signin: missing(
    "Could not verify the saved GitHub sign-in. Sign in again in your browser.",
  ),
  claude_signin: missing("Sign in to Claude Code in your browser."),
  github_browser_signin: true,
  claude_browser_signin: true,
};

type Checks = Record<string, unknown>;

// What a test can reach in the page: the calls the page made, the event a
// sign-in sends, the end of a sign-in, and what the next checks will find.
interface Script {
  calls: [string, unknown][];
  checks: unknown;
  send(event: unknown): void;
  finish(completed: boolean): void;
}

// Opens the page with a scripted app. `checks` is what the setup checks find;
// "running" leaves them without an answer. A sign-in waits until the test
// finishes it.
async function open(
  page: Page,
  scheme: Scheme,
  checks: Checks | "running",
  { size = WINDOW, relay = null }: { size?: typeof WINDOW; relay?: object | null } = {},
): Promise<void> {
  await page.emulateMedia({ colorScheme: scheme });
  await page.setViewportSize(size);
  await page.addInitScript(
    ({ checks, relay }) => {
      const script: Script = { calls: [], checks, send: () => {}, finish: () => {} };
      Object.assign(window, {
        script,
        foragerTest: {
          core: {
            Channel: class {
              constructor(onmessage: (message: unknown) => void) {
                script.send = onmessage;
              }
              close() {
                script.send = () => {};
              }
            },
            async invoke(command: string, args?: unknown) {
              script.calls.push([command, args]);
              switch (command) {
                case "get_state":
                  return { mode: relay ? "Working" : "Idle", reason: null, hive: null, relay };
                case "run_setup_checks_cmd":
                  return script.checks === "running" ? new Promise(() => {}) : script.checks;
                case "sign_in_github":
                case "sign_in_claude_code":
                  return new Promise((resolve) => (script.finish = resolve));
                case "submit_claude_code":
                case "cancel_github_sign_in":
                  return null;
                default:
                  throw new Error(`The test has no answer for ${command}`);
              }
            },
          },
          event: { listen: async () => () => {} },
        },
      });
    },
    { checks, relay },
  );
  await page.goto("/first-run");
  await expect(page.locator("#check-hivectl .check-status")).not.toBeEmpty();
}

const script = <T>(page: Page, run: (script: Script, arg: T) => void, arg: T) =>
  page.evaluate(`(${run})(window.script, ${JSON.stringify(arg)})`);
const send = (page: Page, event: object) => script(page, (app, event) => app.send(event), event);
const finish = (page: Page, checks: Checks) =>
  script(
    page,
    (app, checks) => {
      app.checks = checks;
      app.finish(true);
    },
    checks,
  );
const calls = (page: Page, command: string) =>
  page.evaluate(
    (command) =>
      (window as unknown as { script: Script }).script.calls
        .filter(([name]) => name === command)
        .map(([, args]) => args),
    command,
  );

// The rows of the check list as the contributor sees them.
const rows = (page: Page) =>
  page
    .getByRole("list", { name: "Setup checks" })
    .getByRole("listitem")
    .evaluateAll((items) =>
      items.map((item) =>
        [
          item.querySelector("h2")?.textContent,
          item.getAttribute("data-state"),
          item.querySelector(".check-status")?.textContent,
        ].join(": "),
      ),
    );

// The buttons that can be seen, in the order Tab goes through them.
const buttons = async (page: Page) =>
  (await page.getByRole("button").allInnerTexts()).map((text) => text.trim());

// What does not fit: the boxes with more in them than they show, and the
// buttons that are not wholly inside the window.
const overflow = (page: Page) =>
  page.evaluate(() => {
    const name = (el: Element) => `${el.tagName.toLowerCase()} ${el.id || el.className}`.trim();
    const boxes = [...document.querySelectorAll("*")].filter(
      (el) =>
        el === document.documentElement ||
        (getComputedStyle(el).overflowY !== "visible" && el.clientWidth > 1),
    );
    return {
      wide: boxes.filter((el) => el.scrollWidth > el.clientWidth).map(name),
      tall: boxes.filter((el) => el.scrollHeight > el.clientHeight).map(name),
      cut: [...document.querySelectorAll("button")]
        .filter((el) => el.getClientRects().length > 0)
        .filter((el) => {
          const box = el.getBoundingClientRect();
          return box.left < 0 || box.right > innerWidth || box.top < 0 || box.bottom > innerHeight;
        })
        .map(name),
    };
  });
const NOTHING = { wide: [], tall: [], cut: [] };

// Runs last in a test: the page is in its colours, carries no inline style
// and has no accessibility violation, contrast included.
async function looksRight(page: Page, scheme: Scheme): Promise<void> {
  await expect(page.locator("body")).toHaveCSS("background-color", PAGE_COLOUR[scheme]);
  await expect(page.locator("style, [style]")).toHaveCount(0);
  expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
}

for (const scheme of SCHEMES) {
  test.describe(`Welcome page, ${scheme} scheme`, () => {
    test("fits the window without scrolling when every check passes", async ({ page }) => {
      await open(page, scheme, passed);
      await expect(page.locator("#continue-hint")).toHaveText(
        "All checks passed. Click Continue to proceed.",
      );

      expect(await overflow(page)).toEqual(NOTHING);
      expect(await rows(page)).toEqual([
        "1. Container runtime: ready: Ready",
        "2. hivectl: ready: Ready",
        "3. GitHub sign-in: ready: Signed in",
        "4. Claude Code sign-in: ready: Signed in",
      ]);
      expect(await buttons(page)).toEqual([
        "Help with this page",
        "Renew GitHub sign-in",
        "Recheck setup",
        "View Permissions",
        "Continue",
      ]);
      await expect(page.getByRole("button", { name: "Continue" })).toBeEnabled();
      await looksRight(page, scheme);
    });

    for (const [check, checks, button, note] of [
      ["3. GitHub sign-in", githubSignedOut, "Sign in to GitHub", "One step left: GitHub sign-in."],
      [
        "4. Claude Code sign-in",
        claudeSignedOut,
        "Sign in to Claude Code",
        "Step 4 of 4: Claude Code sign-in.",
      ],
    ] as const) {
      test(`fits the window without scrolling when ${check} fails`, async ({ page }) => {
        await open(page, scheme, checks);
        await expect(page.locator("#continue-hint")).toHaveText(note);

        expect(await overflow(page)).toEqual(NOTHING);
        expect(await rows(page)).toContain(`${check}: failing: Do this now`);
        await expect(page.getByRole("button", { name: button })).toBeVisible();
        const next = page.getByRole("button", { name: "Continue" });
        await expect(next).toBeDisabled();
        await expect(next).toHaveAccessibleDescription(note);
        await looksRight(page, scheme);
      });
    }

    test("shows every check as running until the checks answer", async ({ page }) => {
      await open(page, scheme, "running");

      expect(await rows(page)).toEqual([
        "1. Container runtime: checking: Checking…",
        "2. hivectl: checking: Checking…",
        "3. GitHub sign-in: checking: Checking…",
        "4. Claude Code sign-in: checking: Checking…",
      ]);
      expect(await buttons(page)).toEqual([
        "Help with this page",
        "Recheck setup",
        "View Permissions",
        "Continue",
      ]);
      await looksRight(page, scheme);
    });

    test("fits the smallest window from side to side, with the action bar in view", async ({
      page,
    }) => {
      for (const checks of [passed, githubSignedOut, allFailing]) {
        await open(page, scheme, checks, { size: SMALLEST, relay: {} });
        await expect(page.locator("#continue-hint")).not.toHaveText(/Checking/);
        await expect(page.getByRole("link", { name: "See what Forager is doing" })).toBeVisible();

        expect((await overflow(page)).wide).toEqual([]);
        for (const name of ["Recheck setup", "View Permissions", "Continue"]) {
          await expect(page.getByRole("button", { name })).toBeInViewport({ ratio: 1 });
        }
        await looksRight(page, scheme);
      }
    });

    test("shows the GitHub code and Cancel in the row of the check", async ({ page }) => {
      await open(page, scheme, githubSignedOut);
      const row = page.locator("#check-github");
      const signIn = row.getByRole("button", { name: "Sign in to GitHub" });
      await signIn.click();
      await send(page, { event: "github_started", attempt_id: 7 });
      await send(page, { event: "device_code", code: "WXYZ-1234" });
      await send(page, { event: "device_opened", opened: true });

      await expect(row.getByText("Type this code there and approve the request:")).toBeVisible();
      await expect(row.getByText("WXYZ-1234")).toBeVisible();
      await expect(page.locator("#continue-hint")).toHaveText(
        "Step 3 of 4: waiting for you to approve in the browser.",
      );
      await expect(signIn).toBeHidden();
      await expect(page.getByRole("button", { name: "Recheck setup" })).toBeDisabled();
      expect(await overflow(page)).toEqual(NOTHING);
      await looksRight(page, scheme);

      await row.getByRole("button", { name: "Cancel GitHub sign-in" }).click();
      expect(await calls(page, "cancel_github_sign_in")).toEqual([{ attemptId: 7 }]);
    });

    test("shows the GitHub check as ready, with Renew, when the sign-in ends", async ({ page }) => {
      await open(page, scheme, githubSignedOut);
      await page.getByRole("button", { name: "Sign in to GitHub" }).click();
      await send(page, { event: "github_started", attempt_id: 7 });
      await send(page, { event: "device_code", code: "WXYZ-1234" });
      await send(page, { event: "device_opened", opened: true });
      await finish(page, passed);

      await expect(page.getByRole("button", { name: "Renew GitHub sign-in" })).toBeEnabled();
      await expect(page.getByRole("button", { name: "Cancel GitHub sign-in" })).toBeHidden();
      await expect(page.locator("#github-device-instructions")).toBeHidden();
      expect(await rows(page)).toContain("3. GitHub sign-in: ready: Signed in");
      await looksRight(page, scheme);
    });

    test("asks for the Claude code in a dialog that is easy to read and use", async ({ page }) => {
      await open(page, scheme, claudeSignedOut);
      await page.getByRole("button", { name: "Sign in to Claude Code" }).click();
      await send(page, {
        event: "need_code",
        prompt_id: 3,
        url: "https://claude.ai/oauth/authorize?state=fixture",
      });

      const dialog = page.getByRole("dialog", { name: "Finish Claude Code sign-in" });
      const input = dialog.getByLabel("Paste the sign-in code from Claude in your browser.");
      await expect(input).toBeFocused();
      await looksRight(page, scheme);

      await page.keyboard.type("code-from-claude");
      await page.keyboard.press("Tab");
      // The link to the sign-in page comes before the buttons.
      await expect(dialog.getByRole("link", { name: "Open the sign-in page" })).toBeFocused();
      await page.keyboard.press("Tab");
      await expect(dialog.getByRole("button", { name: "Submit code" })).toBeFocused();
      await page.keyboard.press("Tab");
      await expect(dialog.getByRole("button", { name: "Cancel" })).toBeFocused();
      await input.press("Enter");
      await expect(dialog).toBeHidden();
      expect(await calls(page, "submit_claude_code")).toEqual([
        { promptId: 3, code: "code-from-claude" },
      ]);
    });

    test("leads to the status page and back", async ({ page }) => {
      await open(page, scheme, passed, { relay: {} });
      await page.getByRole("link", { name: "See what Forager is doing" }).click();
      await expect(page).toHaveURL(/\/simple-view$/);
      await page.goBack();

      await expect(page.locator("#continue-hint")).toHaveText(
        "All checks passed. Click Continue to proceed.",
      );
      await looksRight(page, scheme);
    });
  });
}
