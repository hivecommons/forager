import { expect, test } from "@playwright/test";
import type { Page } from "@playwright/test";

// serve redirects the .html URL and drops its query string.
const firstRunUrl = "/first-run";

const relay = {
  hive_name: "example-hive",
  status: "working",
  isolation: "podman",
  version: "6.0.0",
};

// A scripted service and app. `get_state` answers with a state that has the
// relay given (or the mode and reason given), or fails when `service` is
// 'down'. The setup checks report GitHub as signed out, so Continue stays
// disabled.
const open = async (
  page: Page,
  service:
    { relay: typeof relay | null; mode?: string; reason?: Record<string, unknown> | null } | "down",
) => {
  await page.addInitScript((service) => {
    const commands: string[] = [];
    const handlers = new Map<string, ((event: { payload: unknown }) => void)[]>();
    Object.assign(window, {
      commands,
      // The app's `forager://state` event, with a state that has the relay given.
      pushRelay(next: unknown) {
        for (const handler of handlers.get("forager://state") ?? []) {
          handler({
            payload: {
              mode: next ? "Working" : "Idle",
              reason: null,
              hive: { hub_url: "https://hub.example", hive_name: "example-hive" },
              relay: next,
              task: null,
              quota: null,
            },
          });
        }
      },
      __TAURI__: {
        core: {
          async invoke(command: string) {
            commands.push(command);
            switch (command) {
              case "get_state":
                if (service === "down") throw new Error("Service is starting");
                return {
                  mode: service.mode ?? (service.relay ? "Working" : "Idle"),
                  reason: service.reason ?? null,
                  hive: { hub_url: "https://hub.example", hive_name: "example-hive" },
                  relay: service.relay,
                  task: null,
                  quota: null,
                };
              case "run_setup_checks_cmd":
                return {
                  container_runtime: "Ok",
                  hivectl: "Ok",
                  github_signin: { Missing: { fix: "Sign in to GitHub to continue." } },
                  claude_signin: "Ok",
                  github_browser_signin: true,
                  claude_browser_signin: true,
                };
              default:
                throw new Error(`Unexpected Tauri command: ${command}`);
            }
          },
        },
        event: {
          async listen(event: string, handler: (event: { payload: unknown }) => void) {
            handlers.set(event, [...(handlers.get(event) ?? []), handler]);
            return () => {};
          },
        },
      },
    });
  }, service);
  await page.goto(firstRunUrl);
  // The checks have answered, and one of them fails.
  await expect(page.locator("#continue-hint")).toHaveText(
    "Fix the following to continue: GitHub Sign-In",
  );
  await expect(page.getByRole("button", { name: "Continue" })).toBeDisabled();
};

// The page has asked the service for its state and has had the answer.
const stateWasRead = (page: Page) =>
  expect
    .poll(() => page.evaluate(() => (window as unknown as { commands: string[] }).commands))
    .toContain("get_state");

const simpleViewLink = (page: Page) =>
  page.getByRole("link", { name: "See what Forager is doing" });

// The app sends the page a `forager://state` event: the service's state has changed.
const pushRelay = (page: Page, next: typeof relay | null) =>
  page.evaluate(
    (next) => (window as unknown as { pushRelay(next: unknown): void }).pushRelay(next),
    next,
  );

test("a window opened while a relay runs links to what Forager is doing, even with a failing check", async ({
  page,
}) => {
  await open(page, { relay });

  await expect(simpleViewLink(page)).toBeVisible();
  await expect(simpleViewLink(page)).toHaveAttribute("href", "simple-view.html");
  await expect(page.getByRole("button", { name: "Continue" })).toBeDisabled();
});

test("with no relay the link to what Forager is doing stays hidden", async ({ page }) => {
  await open(page, { relay: null });
  await stateWasRead(page);

  await expect(simpleViewLink(page)).toBeHidden();
  await expect(page.locator("#continue-hint")).toHaveText(
    "Fix the following to continue: GitHub Sign-In",
  );
});

test("a restart that paused lending links to the resume prompt", async ({ page }) => {
  await open(page, {
    relay: null,
    mode: "NeedsAttention",
    reason: { LendingPausedAfterRestart: { action: "Click Start to resume lending" } },
  });
  await stateWasRead(page);

  await expect(simpleViewLink(page)).toBeVisible();
  await expect(simpleViewLink(page)).toHaveAttribute("href", "simple-view.html");
});

test("a service that does not answer leaves the link hidden and the checklist as it is", async ({
  page,
}) => {
  await open(page, "down");
  await stateWasRead(page);

  await expect(simpleViewLink(page)).toBeHidden();
  await expect(page.locator("#continue-hint")).toHaveText(
    "Fix the following to continue: GitHub Sign-In",
  );
});

test("a relay that starts while the checklist is open brings up the link to what Forager is doing", async ({
  page,
}) => {
  await open(page, { relay: null });
  await stateWasRead(page);
  await expect(simpleViewLink(page)).toBeHidden();

  await pushRelay(page, relay);

  await expect(simpleViewLink(page)).toBeVisible();
  await expect(page.getByRole("button", { name: "Continue" })).toBeDisabled();
});

test("a state without a relay that arrives while the checklist is open takes the link away", async ({
  page,
}) => {
  await open(page, { relay });
  await expect(simpleViewLink(page)).toBeVisible();

  await pushRelay(page, null);

  await expect(simpleViewLink(page)).toBeHidden();
  await expect(page.getByRole("button", { name: "Continue" })).toBeDisabled();
});

const INSTALL_HIVECTL = "Install hivectl (see the README), then restart Forager.";

// The checks of a computer without hivectl. `offered` is whether hive's
// release has one to download, and `refusal` why the install fails, if it does.
const openWithoutHivectl = async (page: Page, offered: boolean, refusal: string | null = null) => {
  await page.addInitScript(
    ({ offered, refusal, fix }) => {
      let installed = false;
      Object.assign(window, {
        __TAURI__: {
          core: {
            async invoke(command: string) {
              switch (command) {
                case "get_state":
                  return { mode: "Idle", reason: null, hive: null, relay: null };
                case "run_setup_checks_cmd":
                  return {
                    container_runtime: "Ok",
                    hivectl: installed ? "Ok" : { Missing: { fix } },
                    github_signin: "Ok",
                    claude_signin: "Ok",
                    github_browser_signin: true,
                    claude_browser_signin: true,
                    hivectl_download: offered && !installed,
                  };
                case "install_hivectl":
                  if (refusal !== null) throw refusal;
                  installed = true;
                  return null;
                default:
                  throw new Error(`Unexpected Tauri command: ${command}`);
              }
            },
          },
          event: { listen: async () => () => {} },
        },
      });
    },
    { offered, refusal, fix: INSTALL_HIVECTL },
  );
  await page.goto(firstRunUrl);
  await expect(page.locator("#check-hivectl .check-status")).toHaveText("Missing");
};

const downloadButton = (page: Page) =>
  page.getByRole("button", { name: "Download and install hivectl" });

test("without a signed hivectl in hive's release only the install instruction shows", async ({
  page,
}) => {
  await openWithoutHivectl(page, false);

  await expect(page.locator("#check-hivectl .check-fix")).toHaveText(INSTALL_HIVECTL);
  await expect(downloadButton(page)).toBeHidden();
});

test("hivectl can be installed from the checklist when hive's release has it", async ({ page }) => {
  await openWithoutHivectl(page, true);

  await downloadButton(page).click();

  await expect(page.locator("#check-hivectl .check-status")).toHaveText("Ready");
  await expect(downloadButton(page)).toBeHidden();
  await expect(page.getByRole("button", { name: "Continue" })).toBeEnabled();
});

test("a hivectl that cannot be verified leaves the check failing and says why", async ({
  page,
}) => {
  const refusal = "The hivectl download does not match its checksum. Nothing was installed.";
  await openWithoutHivectl(page, true, refusal);

  await downloadButton(page).click();

  await expect(page.locator("#signin-progress")).toHaveText(refusal);
  await expect(page.locator("#check-hivectl .check-status")).toHaveText("Missing");
  await expect(downloadButton(page)).toBeEnabled();
  await expect(page.getByRole("button", { name: "Continue" })).toBeDisabled();
});
