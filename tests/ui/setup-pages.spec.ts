import { expect, test } from "./scripted-service.ts";
import type { Page } from "@playwright/test";

// What the pages for setting up say while something is asked, and after it
// failed: nothing that is no longer true.

interface Script {
  answer(what: unknown): void;
  refuseRole: boolean;
}

const HIVE = { hub_url: "https://hub.example", hive_name: "Alpha" };
const STATE = {
  mode: "Idle",
  reason: null,
  relay: null,
  quota_reserve_percent: 20,
  relay_role: "reviewer",
  relay_model: { model: "claude-opus-5-5", effort: "high" },
  setup: { consent: "Ok" },
  hive: HIVE,
};
const ACCEPTED = { can_start: true, why: null, accepted_models: [], min_effort: null };

// A page with a scripted app. The setup checks fail, and a check of a hive's
// rules has no answer until the test gives one.
const open = async (page: Page, address: string, state: object = STATE) => {
  await page.addInitScript((state) => {
    let shown = state as Record<string, unknown>;
    const script: Script = { answer: () => {}, refuseRole: false };
    Object.assign(window, {
      script,
      foragerTest: {
        core: {
          Channel: class {
            close() {}
          },
          async invoke(command: string, args: { role: string | null }) {
            switch (command) {
              case "get_state":
                return shown;
              case "run_setup_checks_cmd":
                throw "The background service does not answer.";
              case "default_hub":
                return "https://hub.example";
              case "list_hub_hives":
                return [];
              case "joined_hives":
                return [{ name: "Alpha", hub: "https://hub.example", active: true }];
              case "offered_models":
                return { models: ["claude-opus-5-5", "claude-sonnet-5-5"], all_answered: true };
              case "check_hive_rules":
                return new Promise((give) => (script.answer = give));
              case "set_relay_role":
                if (script.refuseRole) throw "The disk is full.";
                return (shown = { ...shown, relay_role: args.role });
              default:
                throw new Error(`The test has no answer for ${command}`);
            }
          },
        },
        event: { listen: async () => () => {} },
      },
    });
  }, state);
  await page.goto(address);
};

const answer = (page: Page) =>
  page.evaluate((what) => (window as unknown as { script: Script }).script.answer(what), ACCEPTED);

test("Welcome: a check that could not be made is not shown as going on", async ({ page }) => {
  await open(page, "/first-run");

  await expect(page.getByText("Could not complete setup checks:")).toBeVisible();
  await expect(page.locator(".check-status").filter({ hasText: "Checking" })).toHaveCount(0);
  await expect(page.locator('.check[data-state="checking"]')).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Continue" })).toBeDisabled();
});

test("Hives: a role that was not saved is forgotten once the box has the saved one", async ({
  page,
}) => {
  await open(page, "/choose-hive");
  const role = page.locator("#role");
  const line = page.locator("#role-status");
  const refuse = (refused: boolean) =>
    page.evaluate((refused) => {
      (window as unknown as { script: Script }).script.refuseRole = refused;
    }, refused);

  await expect(role).toHaveValue("reviewer");
  await refuse(true);
  await role.fill("merger");
  await role.blur();
  await expect(line).toHaveText("Could not save the role: The disk is full.");
  await role.fill("reviewer");
  await role.blur();
  await expect(line).toHaveText("");

  // What was saved stays there.
  await refuse(false);
  await role.fill("merger");
  await role.blur();
  const saved = 'The relay will ask the hive for the role "merger".';
  await expect(line).toHaveText(saved);
  await role.fill("merger ");
  await role.blur();
  await expect(line).toHaveText(saved);
});

test("Hives: while the hive is asked about its rules, the page says that", async ({ page }) => {
  await open(page, "/choose-hive");
  const why = page.locator("#start-why");
  const start = page.getByRole("button", { name: "Start", exact: true });

  await expect(why).toHaveText("Asking the hive about its rules…");
  // A wait is not an error.
  await expect(why).not.toHaveClass(/text-danger/);
  await expect(start).toBeDisabled();
  await answer(page);
  await expect(why).toHaveText("");
  await expect(start).toBeEnabled();

  await page.getByLabel("Effort", { exact: true }).selectOption("low");
  await expect(why).toHaveText("Asking the hive about its rules…");
  await answer(page);
  await expect(why).toHaveText("");

  // While a model name is typed the hive is asked nothing.
  await page.getByLabel("Model", { exact: true }).selectOption("Another model…");
  await page.getByLabel("Model name").pressSequentially("cl");
  await expect(why).toHaveText("Choose a model and effort to check them against the hive's rules.");
  await expect(why).toHaveClass(/text-danger/);
});

test("Hives: without the agreement, that comes before the hive's answer", async ({ page }) => {
  await open(page, "/choose-hive", {
    ...STATE,
    setup: { consent: { Missing: { fix: "Agree." } } },
  });

  await expect(page.locator("#start-why")).toHaveText(
    "Read and agree to the statement about what Forager will do first.",
  );
});
