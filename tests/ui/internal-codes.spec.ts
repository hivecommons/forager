import { expect, test } from "@playwright/test";
import type { Page } from "@playwright/test";

// A scripted app. A command in `refusals` fails with the text given for it: a
// string, as the window process gives the page the error of a failed command.
// A command in `unanswered` never answers. Any other command answers with the
// value given for it in `answers`, and fails when it has none.
const open = async (
  page: Page,
  url: string,
  answers: Record<string, unknown>,
  refusals: Record<string, string>,
  unanswered: string[] = [],
) => {
  await page.addInitScript(
    ({ answers, refusals, unanswered }) => {
      Object.assign(window, {
        __TAURI__: {
          core: {
            async invoke(command: string) {
              if (unanswered.includes(command)) return new Promise(() => {});
              if (command in refusals) throw refusals[command];
              if (command in answers) return answers[command];
              throw new Error(`The test has no answer for ${command}`);
            },
          },
          event: { listen: async () => () => {} },
        },
      });
    },
    { answers, refusals, unanswered },
  );
  await page.goto(url);
};

const hub = "https://hub.example";

// What the service answers a window whose token it does not accept, as the
// window process hands it on: the service's words, then its code in brackets.
const badToken = "Invalid authentication token (auth_failed)";
// The same refusal, as the window process words it when it checks whether
// the service is running.
const unusable = `The Forager service is running but cannot be used: ${badToken}`;

const state = (hive: string | null, consent: unknown = "Ok") => ({
  mode: "Idle",
  reason: null,
  relay: null,
  task: null,
  quota: null,
  setup: { consent },
  hive: hive === null ? null : { hub_url: hub, hive_name: hive },
});

// "Choose a hive" with one hive on the hub, Alpha, which is joined or not.
const chooseHive = (joined: boolean) => ({
  get_state: state(joined ? "Alpha" : null),
  default_hub: hub,
  list_hub_hives: [
    { name: "Alpha", description: null, open_work: 3, hub_url: hub, needs_access: false, joined },
  ],
  joined_hives: joined ? [{ name: "Alpha", hub, active: true, disabled: false }] : [],
  check_hive_rules: {
    can_start: true,
    why: null,
    accepted_models: ["Alpha-model"],
    min_effort: null,
  },
});

const statement = { points: ["One point."], confirmation: "I agree.", tool: "claude" };

test("Choose a hive says why a role was not saved, without a code", async ({ page }) => {
  await open(page, "/choose-hive.html", chooseHive(true), {
    set_relay_role:
      "A role name is at most 64 letters, digits, '-' or '_', such as \"reviewer\" (INVALID_ROLE)",
  });
  const role = page.getByLabel("Agent role (optional)");
  await role.fill("two words");
  await role.blur();

  await expect(page.locator("#role-status")).toHaveText(
    "Could not save the role: A role name is at most 64 letters, digits, '-' or '_', such as \"reviewer\"",
  );
});

test("Choose a hive says why a hive was not joined, without a code", async ({ page }) => {
  await open(page, "/choose-hive.html", chooseHive(false), {
    join_hive: "HTTP request failed: the hub did not answer (JOIN_FAILED)",
  });
  await page.getByRole("button", { name: "Join Alpha" }).click();

  await expect(page.getByRole("status")).toHaveText(
    "Could not join Alpha: HTTP request failed: the hub did not answer",
  );
});

test("Choose a hive says why the service is not answering, without a code", async ({ page }) => {
  // The hub's address never arrives, so the page does not go on to list the
  // hives, which would replace the line.
  await open(page, "/choose-hive.html", {}, { get_state: badToken }, ["default_hub"]);

  await expect(page.getByRole("status")).toHaveText(
    "Forager's background service is not answering: Invalid authentication token",
  );
});

test("the consent page says why the statement did not load, without a code", async ({ page }) => {
  await open(page, "/consent.html", { consent_statement: statement }, { get_state: badToken });

  await expect(page.getByRole("status")).toHaveText(
    "Could not load the statement: Invalid authentication token",
  );
});

test("the consent page says why the agreement was not recorded, without a code", async ({
  page,
}) => {
  await open(
    page,
    "/consent.html",
    {
      consent_statement: statement,
      get_state: state("Alpha", { Missing: { fix: "Agree to the statement." } }),
    },
    { give_consent: "Join Alpha before agreeing to work for it (CONSENT_NOT_JOINED)" },
  );
  await page.getByLabel("I agree.").check();
  await page.getByRole("button", { name: "Agree" }).click();

  await expect(page.getByRole("status")).toHaveText(
    "Could not record your agreement: Join Alpha before agreeing to work for it",
  );
});

test("the setup checklist says why the checks did not finish, without a code", async ({ page }) => {
  await open(
    page,
    "/first-run.html",
    { get_state: state(null) },
    { run_setup_checks_cmd: unusable },
  );

  await expect(page.locator("#continue-hint")).toHaveText(
    "Could not complete setup checks: The Forager service is running but cannot be used: Invalid authentication token",
  );
});

test("the status page says why the service is not answering, without a code", async ({ page }) => {
  await open(page, "/simple-view.html", {}, { get_state: badToken });

  await expect(page.locator("#connection-error")).toHaveText(
    "Forager's background service is not answering: Invalid authentication token",
  );
});

test("the status page says why the service did not restart, without a code", async ({ page }) => {
  await open(
    page,
    "/simple-view.html",
    {},
    { get_state: "No such file or directory (os error 2)", restart_service: unusable },
  );
  await page.getByRole("button", { name: "Restart service" }).click();

  await expect(page.locator("#error")).toHaveText(
    "Forager could not restart the background service: The Forager service is running but cannot be used: Invalid authentication token",
  );
});

// The two errors below carry no code: the words in brackets are the error's
// own, and only a code is left out.
test("Choose a hive keeps an error's own word in brackets", async ({ page }) => {
  await open(page, "/choose-hive.html", chooseHive(false), {
    list_hub_hives: "HTTP request failed: the hub answered 503 (unavailable)",
  });

  await expect(page.getByRole("status")).toHaveText(
    "Could not list the hub's hives: HTTP request failed: the hub answered 503 (unavailable)",
  );
});

test("the status page keeps an error's own words in brackets", async ({ page }) => {
  await open(
    page,
    "/simple-view.html",
    {},
    { get_state: "No such file or directory (os error 2)" },
  );

  await expect(page.locator("#connection-error")).toHaveText(
    "Forager's background service is not answering: No such file or directory (os error 2)",
  );
});

test("the status page keeps an error's own word in brackets in front of a code", async ({
  page,
}) => {
  const working = {
    ...state("Alpha"),
    mode: "Working",
    relay: { hive_name: "Alpha", status: "working", isolation: "podman", version: "6.0.0" },
  };
  await open(
    page,
    "/simple-view.html",
    { get_state: working },
    {
      pause:
        "The relay's task could not be paused and is still running: the hub answered 503 (unavailable) (RELAY_PAUSE_FAILED)",
    },
  );
  await page.getByRole("button", { name: "Pause" }).click();

  await expect(page.locator("#error")).toHaveText(
    "Forager could not do that: The relay's task could not be paused and is still running: the hub answered 503 (unavailable)",
  );
});
