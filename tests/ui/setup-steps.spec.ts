import { expect, test } from "./scripted-service.ts";
import type { Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

// The setup steps of the Welcome page, as someone sees them who starts with
// nothing on the computer. `help` is what the setup checks sends.

const missing = (fix: string) => ({ Missing: { fix } });
const RECHECK = "Then press Recheck setup.";
const ready = {
  container_runtime: "Ok",
  hivectl: "Ok",
  github_signin: "Ok",
  claude_signin: "Ok",
  github_browser_signin: true,
  claude_browser_signin: true,
  hivectl_download: false,
  help: {},
};
const signup = { note: "No GitHub account?", link: "github_signup" };
const nothing = {
  container_runtime: missing(`Install Podman: in a terminal, run this command. ${RECHECK}`),
  hivectl: missing(
    "Forager downloads hivectl from hive's latest release, checks its signature and puts it in ~/.local/bin.",
  ),
  github_signin: missing("Finish the hivectl step first."),
  claude_signin: missing("Finish the hivectl step first."),
  github_browser_signin: false,
  claude_browser_signin: false,
  hivectl_download: true,
  help: {
    container_runtime: {
      todo: "install a container runtime",
      command: "sudo dnf install podman",
      note: "This is the command for Fedora Linux.",
      link: "podman_install",
    },
    hivectl: { todo: "install hivectl", command: null, note: null, link: "hivectl_yourself" },
    github_signin: { todo: "sign in to GitHub", command: null, ...signup },
    claude_signin: { todo: "sign in to Claude Code", command: null, note: null, link: null },
  },
};
const noHivectl = { ...nothing, container_runtime: "Ok" };
const signedOut = {
  ...ready,
  github_signin: missing("Sign in to GitHub in your browser."),
  claude_signin: missing("Sign in to Claude Code in your browser."),
  help: {
    github_signin: { todo: "sign in to GitHub", command: null, ...signup },
    claude_signin: nothing.help.claude_signin,
  },
};
const noClaude = {
  ...ready,
  claude_signin: missing(
    `Claude Code is not installed. In a terminal, run this command. ${RECHECK}`,
  ),
  claude_browser_signin: false,
  help: {
    claude_signin: {
      todo: "install Claude Code, then sign in",
      command: "curl -fsSL https://claude.ai/install.sh | bash",
      note: "The sign-in button comes here after that.",
      link: "claude_install",
    },
  },
};
const brokenPodman = {
  ...ready,
  container_runtime: missing(
    `Podman is installed but cannot run containers. In a terminal, run this command and fix the error it reports. ${RECHECK}`,
  ),
  help: {
    container_runtime: {
      todo: "fix the error of Podman",
      command: "podman info",
      note: null,
      link: "podman_errors",
    },
  },
};

interface Script {
  calls: [string, unknown][];
  copied: string[];
  checks: unknown;
  // The channels the page made, oldest first: what the server sends one is
  // delivered by `deliver`, also after the page closed it.
  channels: { deliver(event: unknown): void }[];
  send(event: unknown): void;
  finish(completed: boolean): void;
  state(state: unknown): void;
}

// Opens the page with a scripted app. The checks find `checks`, and a sign-in
// or a download waits until `end` is called.
async function open(
  page: Page,
  checks: object,
  { tool = "claude", clipboard = true }: { tool?: string; clipboard?: boolean } = {},
): Promise<void> {
  await page.addInitScript(
    ({ checks, tool, clipboard }) => {
      const idle = { mode: "Idle", reason: null, hive: null, relay: null, tool };
      const script: Script = {
        calls: [],
        copied: [],
        checks,
        channels: [],
        send: () => {},
        finish: () => {},
        state: () => {},
      };
      Object.defineProperty(navigator, "clipboard", {
        value: {
          async writeText(text: string) {
            if (!clipboard) throw new Error("not allowed");
            script.copied.push(text);
          },
        },
      });
      Object.assign(window, {
        script,
        foragerTest: {
          core: {
            Channel: class {
              // What the page hears, until it closes the channel.
              hear: (message: unknown) => void;
              open = true;
              constructor(onmessage: (message: unknown) => void) {
                this.hear = onmessage;
                script.channels.push(this);
                script.send = (message) => this.deliver(message);
              }
              deliver(message: unknown) {
                if (this.open) this.hear(message);
              }
              close() {
                this.open = false;
              }
            },
            async invoke(command: string, args?: unknown) {
              script.calls.push([command, args]);
              switch (command) {
                case "get_state":
                  return idle;
                case "run_setup_checks_cmd":
                  return script.checks;
                case "sign_in_github":
                case "sign_in_claude_code":
                case "install_hivectl":
                  return new Promise((resolve) => (script.finish = resolve));
                case "cancel_github_sign_in":
                  return script.finish(false);
                default:
                  throw new Error(`The test has no answer for ${command}`);
              }
            },
          },
          event: {
            listen: async (_: string, run: (event: { payload: unknown }) => void) => {
              script.state = (part) => run({ payload: { ...idle, ...(part as object) } });
              return () => {};
            },
          },
        },
      });
    },
    { checks, tool, clipboard },
  );
  await page.goto("/first-run");
  await expect(page.locator("#continue-hint")).not.toHaveText(/Checking/);
}

const script = <T>(page: Page, run: (script: Script, arg: T) => void, arg: T) =>
  page.evaluate(`(${run})(window.script, ${JSON.stringify(arg)})`);
const send = (page: Page, event: object) => script(page, (app, event) => app.send(event), event);
const found = (page: Page, checks: object) =>
  script(page, (app, checks) => void (app.checks = checks), checks);
const copied = (page: Page) =>
  page.evaluate(() => (window as unknown as { script: Script }).script.copied);

const steps = (page: Page) =>
  page.locator(".check:visible").evaluateAll((rows) =>
    rows.map((row) => {
      const text = (css: string) => row.querySelector(css)?.textContent?.trim();
      return `${text("h2")}: ${row.getAttribute("data-state")}: ${text(".check-status")}`;
    }),
  );
const note = (page: Page) => page.locator("#continue-hint");
const row = (page: Page, name: string) =>
  page.getByRole("listitem").filter({ has: page.getByRole("heading", { name }) });
const button = (page: Page, name: string | RegExp) => page.getByRole("button", { name });

test("a computer with nothing on it is told to install Podman, and nothing else yet", async ({
  page,
}) => {
  await open(page, nothing);

  expect(await steps(page)).toEqual([
    "1. Container runtime: failing: Do this first",
    "2. hivectl: waiting: Next",
    "3. GitHub sign-in: waiting: After hivectl",
    "4. Claude Code sign-in: waiting: After hivectl",
  ]);
  await expect(note(page)).toHaveText("Step 1 of 4: install a container runtime.");
  const runtime = row(page, "1. Container runtime");
  await expect(runtime.locator("code")).toHaveText("sudo dnf install podman");
  await expect(runtime).toContainText("This is the command for Fedora Linux.");
  await expect(runtime.getByRole("link", { name: "Other systems" })).toHaveAttribute(
    "href",
    "https://podman.io/docs/installation",
  );
  for (const name of ["Download and install hivectl", /Sign in to/])
    await expect(button(page, name)).toHaveCount(0);
  await expect(page.locator("main")).not.toContainText(/gh auth|claude auth|restart/i);

  await button(page, "Copy the command").click();
  expect(await copied(page)).toEqual(["sudo dnf install podman"]);
  await expect(page.getByRole("status")).toHaveText("Copied.");
});

test("a command that cannot be copied is selected", async ({ page }) => {
  await open(page, brokenPodman, { clipboard: false });

  await button(page, "Copy the command").click();
  await expect(page.getByRole("status")).toHaveText(
    "The text is selected: press Ctrl+C to copy it.",
  );
  expect(await page.evaluate(() => getSelection()?.toString())).toBe("podman info");
});

test("a system without a known command gets the page that has it", async ({ page }) => {
  const container_runtime = { ...nothing.help.container_runtime, command: null, note: null };
  await open(page, {
    ...nothing,
    container_runtime: missing(`Install Podman (recommended) or Docker. ${RECHECK}`),
    help: { ...nothing.help, container_runtime },
  });

  await expect(page.locator("code")).toHaveCount(0);
  await expect(page.getByRole("link", { name: "How to install Podman" })).toBeVisible();
});

test("Recheck setup goes on to the next step, and the focus stays on the button", async ({
  page,
}) => {
  await open(page, nothing);
  await found(page, noHivectl);
  const recheck = button(page, "Recheck setup");
  await recheck.focus();
  await page.keyboard.press("Enter");

  await expect(note(page)).toHaveText("Step 2 of 4: install hivectl.");
  expect(await steps(page)).toEqual([
    "1. Container runtime: ready: Ready",
    "2. hivectl: failing: Do this now",
    "3. GitHub sign-in: waiting: After hivectl",
    "4. Claude Code sign-in: waiting: After hivectl",
  ]);
  await expect(recheck).toBeFocused();
});

test("after the hivectl download the focus is on the GitHub step", async ({ page }) => {
  await open(page, noHivectl);
  await expect(page.getByRole("link", { name: "Install it yourself" })).toBeVisible();
  await button(page, "Download and install hivectl").press("Enter");
  await found(page, signedOut);
  await script(page, (app) => app.finish(true), null);

  await expect(note(page)).toHaveText("Step 3 of 4: sign in to GitHub.");
  await expect(button(page, "Sign in to GitHub")).toBeFocused();
  await expect(button(page, "Sign in to Claude Code")).toBeHidden();
  expect((await steps(page)).at(-1)).toBe("4. Claude Code sign-in: waiting: Next");
});

test("the GitHub code can be copied, its page opened again and the sign-in cancelled", async ({
  page,
}) => {
  await open(page, signedOut);
  const github = row(page, "3. GitHub sign-in");
  await expect(github.getByRole("link", { name: "Create one for free" })).toHaveAttribute(
    "href",
    "https://github.com/signup",
  );
  await button(page, "Sign in to GitHub").press("Enter");
  await send(page, { event: "github_started", attempt_id: 7 });
  await expect(button(page, "Cancel GitHub sign-in")).toBeVisible();
  await expect(button(page, "Copy the code")).toBeHidden();
  await send(page, { event: "device_code", code: "ABCD-1234" });
  await send(page, { event: "device_opened", opened: true });

  await expect(note(page)).toHaveText("Step 3 of 4: waiting for you to approve in the browser.");
  await expect(github).toContainText("Your browser has opened a GitHub page.");
  await expect(github).not.toContainText("Sign in to GitHub in your browser.");
  await expect(github.getByRole("link", { name: "Create one for free" })).toBeVisible();
  await expect(github.getByRole("link", { name: "Open the page again" })).toHaveAttribute(
    "href",
    "https://github.com/login/device",
  );
  await expect(button(page, "Copy the code")).toBeFocused();
  await page.keyboard.press("Enter");
  expect(await copied(page)).toEqual(["ABCD-1234"]);

  await button(page, "Cancel GitHub sign-in").press("Enter");
  await expect(page.getByRole("status")).toHaveText("GitHub sign-in cancelled.");
  await expect(note(page)).toHaveText("Step 3 of 4: sign in to GitHub.");
  await expect(button(page, "Sign in to GitHub")).toBeFocused();
  await expect(github).toContainText("Sign in to GitHub in your browser.");
  await expect(page.getByText("ABCD-1234")).toBeHidden();
});

// A computer whose opener finds no browser, WSL2 among them: the sign-in is
// not over. The code is shown with the page to open it at, linked as the
// GitHub step links its page, and the person goes on from the browser that
// shows Forager's own page.
test("the GitHub code is linked to its page when no browser opened", async ({ page }) => {
  await open(page, signedOut);
  const github = row(page, "3. GitHub sign-in");
  await button(page, "Sign in to GitHub").click();
  await send(page, { event: "github_started", attempt_id: 9 });
  await send(page, { event: "device_code", code: "ABCD-1234" });

  // The code is shown before the opener has said whether a browser opened:
  // it is what the person needs next, and an opener that keeps the browser
  // running itself never ends.
  await expect(github).toContainText("Type this code on the GitHub page");
  await expect(github.getByText("ABCD-1234")).toBeVisible();

  await send(page, { event: "device_opened", opened: false });
  await expect(github).toContainText("Forager could not open your browser.");
  await expect(github).toContainText("Open the GitHub page and type this code there:");
  await expect(github.getByRole("link", { name: "Open the page" })).toHaveAttribute(
    "href",
    "https://github.com/login/device",
  );
  await expect(github.getByRole("link", { name: "Open the page again" })).toBeHidden();
  await expect(github.getByText("ABCD-1234")).toBeVisible();
  await expect(button(page, "Cancel GitHub sign-in")).toBeEnabled();

  await button(page, "Cancel GitHub sign-in").click();
  await expect(page.getByRole("status")).toHaveText("GitHub sign-in cancelled.");
});

// The linked GitHub page opens in a tab of its own, as the Claude and issue
// pages do: the code the person has to type stays in reach beside it, also on
// the computer whose opener found no browser — the link is there for exactly
// those.
test("the linked GitHub page opens in a new tab, and the code stays", async ({ page }) => {
  await open(page, signedOut);
  const github = row(page, "3. GitHub sign-in");
  await button(page, "Sign in to GitHub").click();
  await send(page, { event: "github_started", attempt_id: 9 });
  await send(page, { event: "device_code", code: "ABCD-1234" });
  await send(page, { event: "device_opened", opened: false });
  const link = github.getByRole("link", { name: "Open the page" });
  await expect(link).toHaveAttribute("href", "https://github.com/login/device");
  // The GitHub page itself is not fetched: only where the link opened is
  // checked.
  await page.context().route(
    (url) => url.href === "https://github.com/login/device",
    (route) => route.fulfill({ contentType: "text/html", body: "" }),
  );
  const newTab = page.waitForEvent("popup");
  await link.click();
  const tab = await newTab;
  await expect(tab).toHaveURL(/github\.com\/login\/device/);
  expect(page.context().pages()).toHaveLength(2);
  await expect(page).toHaveURL(/first-run/);
  await expect(github.getByText("ABCD-1234")).toBeVisible();
});

// An opener's answer can arrive after the sign-in it belongs to is over: an
// opener that keeps the browser running itself is waited for in the
// background, up to its deadline. What the page no longer waits for must not
// change it: the panel with the code stays away, and its Cancel button with
// it.
test("an opener's late answer does not bring a finished sign-in back", async ({ page }) => {
  await open(page, signedOut);
  const github = row(page, "3. GitHub sign-in");
  await button(page, "Sign in to GitHub").click();
  await send(page, { event: "github_started", attempt_id: 7 });
  await send(page, { event: "device_code", code: "ABCD-1234" });
  await button(page, "Cancel GitHub sign-in").click();
  await expect(page.getByRole("status")).toHaveText("GitHub sign-in cancelled.");

  // The opener answers only now, after the sign-in ended.
  await send(page, { event: "device_opened", opened: true });
  await expect(page.locator("#github-device")).toBeHidden();
  await expect(button(page, "Cancel GitHub sign-in")).toBeHidden();
  await expect(github).not.toContainText("ABCD-1234");
  await expect(github).toContainText("Sign in to GitHub in your browser.");
});

// A second sign-in begun inside that window gets its instructions from its
// own opener alone: the answer of the sign-in before it, arriving late, is
// not its answer.
test("an opener's late answer belongs to the sign-in it came from", async ({ page }) => {
  await open(page, signedOut);
  const github = row(page, "3. GitHub sign-in");
  await button(page, "Sign in to GitHub").click();
  await send(page, { event: "github_started", attempt_id: 7 });
  await send(page, { event: "device_code", code: "ABCD-1234" });
  await button(page, "Cancel GitHub sign-in").click();
  await expect(page.getByRole("status")).toHaveText("GitHub sign-in cancelled.");

  // A second sign-in, whose code is shown before its own opener has said
  // whether a browser opened.
  await button(page, "Sign in to GitHub").click();
  await send(page, { event: "github_started", attempt_id: 8 });
  await send(page, { event: "device_code", code: "WXYZ-9876" });
  await expect(github).toContainText("Type this code on the GitHub page");

  // The first sign-in's opener answers only now, on the channel the first
  // sign-in closed when it ended: the second sign-in's instructions keep
  // saying what its own opener has said — nothing yet.
  await script(
    page,
    (app) => app.channels[0].deliver({ event: "device_opened", opened: true }),
    null,
  );
  await expect(github).toContainText("Type this code on the GitHub page");
  await expect(github).not.toContainText("Your browser has opened a GitHub page.");
  await expect(github.getByText("WXYZ-9876")).toBeVisible();
});

test("a sign-in that passed can still be renewed, and stays passed", async ({ page }) => {
  await open(page, ready);
  await button(page, "Renew GitHub sign-in").click();
  await send(page, { event: "github_started", attempt_id: 8 });
  await send(page, { event: "device_code", code: "WXYZ-9876" });
  await send(page, { event: "device_opened", opened: true });
  await expect(page.getByText("WXYZ-9876")).toBeVisible();
  expect(await steps(page)).toContain("3. GitHub sign-in: ready: Signed in");

  await button(page, "Cancel GitHub sign-in").click();
  await expect(button(page, "Renew GitHub sign-in")).toBeEnabled();
  await expect(button(page, "Continue")).toBeEnabled();
});

test("a Claude Code that is not installed comes with its command and no sign-in", async ({
  page,
}) => {
  await open(page, noClaude);

  await expect(note(page)).toHaveText("Step 4 of 4: install Claude Code, then sign in.");
  const claude = row(page, "4. Claude Code sign-in");
  await expect(claude).toContainText("the free plan does not");
  await expect(claude.locator("code")).toHaveText("curl -fsSL https://claude.ai/install.sh | bash");
  await expect(
    claude.getByRole("link", { name: "Read about installing Claude Code" }),
  ).toHaveAttribute("href", "https://code.claude.com/docs/en/setup");
  await expect(button(page, "Sign in to Claude Code")).toBeHidden();
});

test("agy is the last step and never holds Continue back", async ({ page }) => {
  await open(page, noClaude, { tool: "agy" });

  expect((await steps(page)).at(-1)).toMatch(/^4\. agy sign-in: .*After Start$/);
  await expect(note(page)).toHaveText("All checks passed. Click Continue to proceed.");
  await expect(button(page, "Continue")).toBeEnabled();
});

test("news from the service leaves the focus and the selection alone", async ({ page }) => {
  await open(page, nothing);
  const copy = button(page, "Copy the command");
  await copy.focus();
  await script(page, (app) => app.state({ mode: "NeedsAttention" }), null);

  await expect(copy).toBeFocused();
});

const states = { nothing, noHivectl, signedOut, noClaude, brokenPodman, ready };
for (const colorScheme of ["light", "dark"] as const) {
  for (const [name, checks] of Object.entries(states)) {
    test(`the steps fit and are accessible: ${name}, ${colorScheme}`, async ({ page }) => {
      await page.emulateMedia({ colorScheme });
      for (const size of [
        { width: 800, height: 600 },
        { width: 600, height: 500 },
      ]) {
        await page.setViewportSize(size);
        await open(page, checks);
        if (name === "signedOut") {
          await button(page, "Sign in to GitHub").click();
          await send(page, { event: "github_started", attempt_id: 7 });
          await send(page, { event: "device_code", code: "ABCD-1234" });
          await send(page, { event: "device_opened", opened: true });
        }
        const wide = await page.evaluate(() =>
          [...document.querySelectorAll("*")]
            .filter((el) => el.clientWidth > 1 && el.scrollWidth > el.clientWidth + 1)
            .map((el) => el.className || el.tagName),
        );
        expect(wide).toEqual([]);
        for (const bar of ["Recheck setup", "View Permissions", "Continue"])
          await expect(button(page, bar)).toBeInViewport({ ratio: 1 });
        expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
      }
    });
  }
}
