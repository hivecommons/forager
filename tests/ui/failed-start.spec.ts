import { expect, test } from "./scripted-service.ts";
import type { Page } from "@playwright/test";
import { typeModel } from "./type-model";

// A command the scripted service refuses: what the refusal changes in the
// service's state, and the error the window process gives the page for it.
interface Failure {
  change: Record<string, unknown>;
  error: string;
}

// `hivectl relay start` failed: the state carries the reason, with what
// hivectl said as its action, and the command is answered with an error.
const failedStart: Failure = {
  change: {
    mode: "NeedsAttention",
    reason: { RelayStartFailed: { action: "error: Recipe `contribute-hive-instance` failed" } },
    relay: null,
  },
  error: "The relay could not be started (RELAY_START_FAILED)",
};
const reasonLine =
  "The relay could not be started. error: Recipe `contribute-hive-instance` failed.";

// The status page with a scripted service in the state `initial`. The command
// `failing` is refused: the service changes its state, sends the new state
// to the window, and answers the command with the error.
const openSimpleView = async (
  page: Page,
  initial: Record<string, unknown>,
  failing: string,
  failure: Failure,
) => {
  await page.addInitScript(
    ({ initial, failing, failure }) => {
      let state = initial;
      const handlers = new Map<string, ((event: { payload: unknown }) => void)[]>();
      Object.assign(window, {
        foragerTest: {
          core: {
            async invoke(command: string) {
              if (command === "get_state") return state;
              if (command !== failing) throw new Error(`Unexpected Forager command: ${command}`);
              state = { ...state, ...failure.change };
              for (const handler of handlers.get("forager://state") ?? [])
                handler({ payload: state });
              throw failure.error;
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
    },
    { initial, failing, failure },
  );
  // serve redirects the .html URL and drops its query string.
  await page.goto("/simple-view");
};

// "Choose a hive" with a scripted service: one hive, Alpha, joined and ready
// to start, and a Start the service refuses with `failure`.
const startOnChooseHive = async (page: Page, failure: Failure) => {
  await page.addInitScript((failure) => {
    const hub = "https://hub.example";
    let joined = false;
    let state: Record<string, unknown> = {
      mode: "Idle",
      reason: null,
      relay: null,
      setup: { consent: "Ok" },
      hive: null,
    };
    Object.assign(window, {
      foragerTest: {
        core: {
          async invoke(command: string) {
            switch (command) {
              case "get_state":
                return state;
              case "default_hub":
                return hub;
              case "list_hub_hives":
                return [
                  {
                    name: "Alpha",
                    description: null,
                    open_work: 3,
                    hub_url: hub,
                    needs_access: false,
                    joined,
                  },
                ];
              case "joined_hives":
                return joined ? [{ name: "Alpha", hub, active: true, disabled: false }] : [];
              case "join_hive":
                joined = true;
                state = { ...state, hive: { hub_url: hub, hive_name: "Alpha" } };
                return state;
              case "offered_models":
                throw "no answer";
              case "check_hive_rules":
                return {
                  can_start: true,
                  why: null,
                  accepted_models: ["Alpha-model"],
                  min_effort: null,
                };
              case "set_relay_model":
                // The checked model and effort, saved before every start.
                return state;
              case "start_contributing":
                state = { ...state, ...failure.change };
                throw failure.error;
              default:
                throw new Error(`Unexpected Forager command: ${command}`);
            }
          },
        },
        event: { listen: async () => () => {} },
      },
    });
  }, failure);
  await page.goto("/choose-hive.html");
  await page.getByRole("button", { name: "Join Alpha" }).click();
  await typeModel(page, "Alpha-model");
  await page.getByRole("button", { name: "Start", exact: true }).click();
};

// Lending a restart paused: the status page offers "Start again", which
// sends Start.
const pausedAfterRestart = {
  mode: "NeedsAttention",
  reason: { LendingPausedAfterRestart: { action: "Choose Start again on the Status page" } },
  hive: { hub_url: "https://hub.example", hive_name: "example-hive" },
  relay: null,
  task: null,
  quota: null,
};

test("the status page says a failed start once, and shows no code", async ({ page }) => {
  await openSimpleView(page, pausedAfterRestart, "start_contributing", failedStart);
  await page.getByRole("link", { name: "Start again" }).click();

  // The reason line says it; the error line under the controls stays empty.
  await expect(page.locator("#why")).toHaveText(reasonLine);
  await expect(page.locator("#error")).toHaveText("");
  await expect(page.locator("main")).not.toContainText(/\([A-Z_]+\)/);
});

test("Choose a hive says a failed start once, and shows no code", async ({ page }) => {
  await startOnChooseHive(page, failedStart);

  // The relay line says it; the status line above it stays empty.
  await expect(page.locator("#relay-status")).toHaveText(reasonLine);
  await expect(page.getByRole("status")).toHaveText("");
  await expect(page.locator("main")).not.toContainText(/\([A-Z_]+\)/);
});

test("the status page still reports a failure the state gives no reason for, without its code", async ({
  page,
}) => {
  const working = {
    mode: "Working",
    reason: null,
    hive: { hub_url: "https://hub.example", hive_name: "example-hive" },
    relay: { hive_name: "example-hive", status: "working", isolation: "podman", version: "6.0.0" },
    task: null,
    quota: null,
  };
  await openSimpleView(page, working, "pause", {
    change: {},
    error:
      "The relay's task could not be paused and is still running: hivectl exited with status 1 (RELAY_PAUSE_FAILED)",
  });
  await page.getByRole("button", { name: "Pause" }).click();

  await expect(page.locator("#error")).toHaveText(
    "Forager could not do that: The relay's task could not be paused and is still running: hivectl exited with status 1",
  );
});

test("Choose a hive still reports a refused start the state gives no reason for, without its code", async ({
  page,
}) => {
  await startOnChooseHive(page, {
    change: {},
    error: "Claude Code sign-in: Sign in again. (SETUP_INCOMPLETE)",
  });

  await expect(page.getByRole("status")).toHaveText(
    "Could not start: Claude Code sign-in: Sign in again.",
  );
});
