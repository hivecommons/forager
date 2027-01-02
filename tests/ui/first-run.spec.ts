import { expect, test } from "./scripted-service.ts";
import type { Page } from "@playwright/test";

// serve redirects the .html URL and drops its query string.
const firstRunUrl = "/first-run";

const relay = {
  hive_name: "example-hive",
  status: "working",
  isolation: "podman",
  version: "6.0.0",
};

// A relay added on the Your relays page, as the service lists it.
const docs = {
  name: "docs",
  mode: "Working",
  relay: { ...relay, hive_name: "docs" },
  task: null,
  reason: null,
  quota: null,
};

// A scripted service and app. `get_state` answers with a state that has the
// relay given (or the mode and reason, and the added relays given), or fails
// when `service` is 'down'. The setup checks report GitHub as signed out, so
// Continue stays disabled.
const open = async (
  page: Page,
  service:
    | {
        relay: typeof relay | null;
        mode?: string;
        reason?: Record<string, unknown> | null;
        relays?: object[];
        ended?: object[];
      }
    | "down",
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
      foragerTest: {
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
                  relays: service.relays,
                  ended: service.ended,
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
                throw new Error(`Unexpected Forager command: ${command}`);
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
  await expect(page.locator("#continue-hint")).toHaveText("One step left: GitHub sign-in.");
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

test("the link is there while only an added relay runs", async ({ page }) => {
  await open(page, { relay: null, relays: [docs] });

  await expect(simpleViewLink(page)).toBeVisible();
  await expect(page.getByRole("button", { name: "Continue" })).toBeDisabled();
});

test("the link is there for an added relay that ended by itself", async ({ page }) => {
  const reason = { RelayStopped: { action: "Start it again." } };
  const ended = [{ ...docs, mode: "NeedsAttention", relay: null, reason }];
  await open(page, { relay: null, relays: [], ended });

  await expect(simpleViewLink(page)).toBeVisible();
});

test("with no relay the link to what Forager is doing stays hidden", async ({ page }) => {
  await open(page, { relay: null });
  await stateWasRead(page);

  await expect(simpleViewLink(page)).toBeHidden();
  await expect(page.locator("#continue-hint")).toHaveText("One step left: GitHub sign-in.");
});

test("a restart that paused lending links to the resume prompt", async ({ page }) => {
  await open(page, {
    relay: null,
    mode: "NeedsAttention",
    reason: { LendingPausedAfterRestart: { action: "Choose Start again on the Status page" } },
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
  await expect(page.locator("#continue-hint")).toHaveText("One step left: GitHub sign-in.");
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

const INSTALL_HIVECTL = "Install hivectl. Then press Recheck setup.";

// The checks of a computer without hivectl. `offered` is whether hive's
// release has one to download, and `refusal` why the install fails, if it does.
const openWithoutHivectl = async (page: Page, offered: boolean, refusal: string | null = null) => {
  await page.addInitScript(
    ({ offered, refusal, fix }) => {
      let installed = false;
      Object.assign(window, {
        foragerTest: {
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
                  throw new Error(`Unexpected Forager command: ${command}`);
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
  await expect(page.locator("#check-hivectl .check-status")).toHaveText("Do this now");
};

const downloadButton = (page: Page) =>
  page.getByRole("button", { name: "Download and install hivectl" });

test("without a signed hivectl in hive's release only the install instruction shows", async ({
  page,
}) => {
  await openWithoutHivectl(page, false);

  await expect(page.locator("#check-hivectl .check-help")).toHaveText(INSTALL_HIVECTL);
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
  await expect(page.locator("#check-hivectl .check-status")).toHaveText("Do this now");
  await expect(downloadButton(page)).toBeEnabled();
  await expect(page.getByRole("button", { name: "Continue" })).toBeDisabled();
});
