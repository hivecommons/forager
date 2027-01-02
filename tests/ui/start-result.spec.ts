import { expect, test } from "./scripted-service.ts";
import type { Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

// A start the service refuses: what it changes in the service's state, and
// the error the window process gives the page, with the service's code.
interface Refusal {
  name: string;
  change?: Record<string, unknown>;
  error: string;
  // The one line that says why, and what it says.
  line: "#status" | "#relay-status";
  says: string;
}

const needsAttention = (code: string, detail: Record<string, string>) => ({
  mode: "NeedsAttention",
  reason: { [code]: detail },
});

const roleAction =
  'This hive allows the role "reviewer", but your GitHub login has no grant for it. Ask the hive\'s owner to grant "reviewer" to your login, or clear the role to take general work';
const roleRefused: Refusal = {
  name: "the role is refused",
  change: needsAttention("RoleRefused", { role: "reviewer", action: roleAction }),
  error: "The hive refused this relay's agent role (ROLE_REFUSED)",
  line: "#relay-status",
  says: `The hive refused this relay's agent role. ${roleAction}.`,
};

// The longest text the service keeps of what hivectl said: 200 characters.
const longText = "error: the image could not be pulled from the registry "
  .repeat(4)
  .slice(0, 199)
  .padEnd(200, "x");

const quotaAction = "Use an AI tool with measurable quota, or check your subscription";

const refusals: Refusal[] = [
  roleRefused,
  {
    name: "a setup check fails",
    error: "Claude Code sign-in: Sign in again. (SETUP_INCOMPLETE)",
    line: "#status",
    says: "Could not start: Claude Code sign-in: Sign in again.",
  },
  {
    name: "the consent is gone",
    change: { setup: { consent: { Missing: { fix: "Agree to the statement." } } } },
    error: "Consent required before starting work (CONSENT_NEEDED)",
    line: "#status",
    says: "Could not start: Consent required before starting work",
  },
  {
    name: "the model is refused",
    change: needsAttention("ModelNotAccepted", {
      action: "Choose an accepted model from the hive's list",
    }),
    error: "Chosen model not accepted by this hive (MODEL_NOT_ACCEPTED)",
    line: "#relay-status",
    says: "Chosen model not accepted by this hive. Choose an accepted model from the hive's list.",
  },
  {
    name: "the quota cannot be measured",
    change: needsAttention("QuotaUnmeasurable", { action: quotaAction }),
    error: "Cannot measure quota; not starting work (QUOTA_UNMEASURABLE)",
    line: "#relay-status",
    says: `Cannot measure quota; not starting work. ${quotaAction}.`,
  },
  {
    name: "the launch fails with a long text",
    change: needsAttention("RelayStartFailed", { action: longText }),
    error: "The relay could not be started (RELAY_START_FAILED)",
    line: "#relay-status",
    says: `The relay could not be started. ${longText}.`,
  },
  {
    name: "the service does not answer in time",
    error: "Timed out waiting for the Forager service to reply",
    line: "#status",
    says: "Could not start: Timed out waiting for the Forager service to reply",
  },
];

interface Options {
  // The reason in the service's state when the page opens.
  before?: Record<string, unknown>;
  // The hub does not list its hives until the test says so.
  hubWaits?: boolean;
  // Every role is refused.
  roleRefused?: boolean;
  // Every model and effort is refused.
  modelRefused?: boolean;
}

// Opens "Choose a hive" on a scripted service: the hive Alpha is chosen, a
// model and effort are saved for it, and its rules allow them, so Start can be
// pressed. A start has no answer until `refuse` gives it one.
async function open(page: Page, options: Options = {}): Promise<void> {
  await page.addInitScript((options) => {
    const hub = "https://hub.example";
    let state: Record<string, unknown> = {
      mode: "Idle",
      reason: null,
      relay: null,
      quota: null,
      quota_reserve_percent: 20,
      relay_model: { model: "claude-opus-5-5", effort: "high" },
      setup: { consent: "Ok" },
      hive: { hub_url: hub, hive_name: "Alpha" },
      ...options.before,
    };
    const handlers: ((event: { payload: unknown }) => void)[] = [];
    const send = () => {
      for (const handler of handlers) handler({ payload: state });
    };
    let answerStart: (error: string) => void = () => {};
    let answerHub: () => void = () => {};
    const hives = ["Alpha", "Beta"].map((name) => ({
      name,
      description: null,
      open_work: 3,
      hub_url: `${hub}/${name}`,
      needs_access: true,
      joined: name === "Alpha",
    }));
    Object.assign(window, {
      sendState: send,
      // The service refuses the start. It sends its new state to the window
      // both before and after the answer.
      refuse(change: Record<string, unknown>, error: string) {
        state = { ...state, ...change };
        send();
        answerStart(error);
        setTimeout(send);
      },
      listHives: () => answerHub(),
      foragerTest: {
        core: {
          async invoke(command: string) {
            switch (command) {
              case "get_state":
                return state;
              case "default_hub":
                return hub;
              case "list_hub_hives":
                if (options.hubWaits) await new Promise<void>((resolve) => (answerHub = resolve));
                return hives;
              case "joined_hives":
                return [{ name: "Alpha", hub: `${hub}/Alpha`, active: true, disabled: false }];
              case "offered_models":
                return { models: ["claude-opus-5-5"], all_answered: true };
              case "check_hive_rules":
                return { can_start: true, why: null, accepted_models: [], min_effort: null };
              case "set_relay_role":
                if (options.roleRefused) throw "not a role name (INVALID_ROLE)";
                return state;
              case "set_relay_model":
                if (options.modelRefused) throw "not a model name (INVALID_MODEL)";
                return state;
              case "start_contributing":
                return new Promise((_, reject) => (answerStart = reject));
              default:
                throw new Error(`The test has no answer for ${command}`);
            }
          },
        },
        event: {
          async listen(event: string, handler: (event: { payload: unknown }) => void) {
            if (event === "forager://state") handlers.push(handler);
            return () => {};
          },
        },
      },
    });
  }, options);
  await page.goto("/choose-hive.html");
  await expect(startButton(page)).toBeEnabled();
  if (!options.hubWaits) await expect(page.locator("#hives h3")).toHaveCount(2);
}

const startButton = (page: Page) => page.getByRole("button", { name: "Start", exact: true });

const refuse = (page: Page, { change = {}, error }: Refusal) =>
  page.evaluate(
    ([change, error]) =>
      (window as unknown as { refuse: (change: object, error: string) => void }).refuse(
        change,
        error,
      ),
    [change, error] as const,
  );

// Scrolls the page until the bottom of the Start button is at the bottom of
// the window: the text below it is then outside the window.
const startAtTheBottom = (page: Page) =>
  startButton(page).evaluate((button) => button.scrollIntoView({ block: "end" }));

const sizes = [
  { width: 800, height: 600 },
  { width: 600, height: 500 },
];

for (const refusal of refusals) {
  test(`the reason is in the window, beside Start, when ${refusal.name}`, async ({ page }) => {
    for (const size of sizes) {
      await page.setViewportSize(size);
      await open(page);
      await startAtTheBottom(page);
      await startButton(page).click();
      await refuse(page, refusal);

      const line = page.locator(refusal.line);
      await expect(line).toHaveText(refusal.says);
      await expect(line).toBeInViewport({ ratio: 1 });
      await expect(startButton(page)).toBeInViewport({ ratio: 1 });
      // Said once, without a code, and nothing beside it says the opposite.
      const shown = await page.locator("main").innerText();
      expect(shown.split(refusal.says)).toHaveLength(2);
      expect(shown).not.toMatch(/\([A-Z_]+\)/);
      expect(shown).not.toContain("This hive accepts this setup.");
    }
  });
}

test("Start says that it is starting, in the window and in place of an old reason", async ({
  page,
}) => {
  for (const size of sizes) {
    await page.setViewportSize(size);
    await open(page, { before: roleRefused.change });
    await expect(page.locator("#relay-status")).toHaveText(roleRefused.says);
    await startAtTheBottom(page);
    await startButton(page).click();

    await expect(page.locator("#status")).toHaveText("Starting…");
    await expect(page.locator("#status")).toBeInViewport({ ratio: 1 });
    // The service may send its state, with the old reason, during a start.
    await page.evaluate(() => (window as unknown as { sendState: () => void }).sendState());
    await expect(page.locator("#relay-status")).toHaveText("");
    await expect(startButton(page)).toBeDisabled();
  }
});

test("a refused start is announced once, and again when it is refused again", async ({ page }) => {
  await open(page);
  // Every text put into a line that a screen reader reads out.
  await page.evaluate(() => {
    const said: string[] = [];
    Object.assign(window, { said });
    new MutationObserver((records) => {
      for (const record of records)
        if ((record.target as Element).closest("[aria-live]"))
          for (const node of record.addedNodes) if (node.textContent) said.push(node.textContent);
    }).observe(document.body, { childList: true, subtree: true });
  });
  const said = () => page.evaluate(() => (window as unknown as { said: string[] }).said);

  await startButton(page).click();
  await refuse(page, roleRefused);
  await expect(startButton(page)).toBeEnabled();
  await expect.poll(said).toEqual(["Starting…", roleRefused.says]);

  await startButton(page).click();
  await refuse(page, roleRefused);
  await expect(startButton(page)).toBeEnabled();
  await expect.poll(said).toEqual(["Starting…", roleRefused.says, "Starting…", roleRefused.says]);
});

test("Start stays where it was pressed, and keeps the focus", async ({ page }) => {
  await page.setViewportSize(sizes[0]);
  await open(page, { before: roleRefused.change });
  await startButton(page).evaluate((button) => button.scrollIntoView({ block: "center" }));
  const top = async () => (await startButton(page).boundingBox())!.y;
  const pressedAt = await top();

  await startButton(page).press("Enter");
  await expect(page.locator("#status")).toHaveText("Starting…");
  expect(Math.abs((await top()) - pressedAt)).toBeLessThanOrEqual(1);

  await refuse(page, refusals[1]);
  await expect(page.locator("#status")).toHaveText(refusals[1].says);
  expect(Math.abs((await top()) - pressedAt)).toBeLessThanOrEqual(1);
  await expect(startButton(page)).toBeFocused();
});

test("a role or a model that cannot be saved is said in the window", async ({ page }) => {
  for (const size of sizes) {
    await page.setViewportSize(size);
    await open(page, { modelRefused: true });
    await startAtTheBottom(page);
    await startButton(page).click();
    const status = page.locator("#status");
    await expect(status).toHaveText("Could not save the model and effort: not a model name");
    await expect(status).toBeInViewport({ ratio: 1 });

    await open(page, { roleRefused: true });
    await page.getByLabel("Agent role (optional)").fill("two words");
    await startAtTheBottom(page);
    // The key, not the mouse: the role is saved as its box is left.
    await startButton(page).press("Enter");
    await expect(status).toHaveText(
      "Could not start: the role is not saved. The line under its box says why.",
    );
    await expect(status).toBeInViewport({ ratio: 1 });
    const why = page.locator("#role-status");
    await expect(why).toHaveText("Could not save the role: not a role name");
    await expect(why).toBeInViewport({ ratio: 1 });
  }
});

test("a late list of hives does not replace the reason, and Show hives has its own line back", async ({
  page,
}) => {
  const setupRefused = refusals[1];
  await page.setViewportSize(sizes[0]);
  await open(page, { hubWaits: true });
  await startButton(page).click();
  await refuse(page, setupRefused);
  await page.evaluate(() => (window as unknown as { listHives: () => void }).listHives());
  await expect(page.locator("#hives h3")).toHaveCount(2);
  await expect(page.locator("#status")).toHaveText(setupRefused.says);
  await expect(page.locator("#status")).toBeInViewport({ ratio: 1 });

  await page.getByRole("button", { name: "Show hives" }).click();
  await expect(page.locator("#status")).toHaveText("Loading hives…");
  await expect(page.locator("#status")).toBeInViewport({ ratio: 1 });
});

for (const colorScheme of ["dark", "light"] as const) {
  test(`the reason beside Start is readable in the ${colorScheme} scheme`, async ({ page }) => {
    await page.emulateMedia({ colorScheme });
    await page.setViewportSize(sizes[0]);
    await open(page);
    await startAtTheBottom(page);
    await startButton(page).click();
    await refuse(page, roleRefused);
    await expect(page.locator("#relay-status")).toHaveText(roleRefused.says);
    await expect(page.locator("#relay-status")).toBeInViewport({ ratio: 1 });

    // No rule gives the page itself a background. Naming the colour the
    // browser paints lets axe measure against it.
    await page.addStyleTag({ content: ":root { background-color: Canvas; }" });
    const results = await new AxeBuilder({ page })
      .withRules(["color-contrast"])
      .include("#relay-status")
      .analyze();
    expect(results.violations).toEqual([]);
    // axe measured the line, and did not skip it.
    expect(results.passes.flatMap((rule) => rule.nodes)).toHaveLength(1);
  });
}

test("the buttons of a hive do not touch", async ({ page }) => {
  await open(page);
  const box = async (name: string) =>
    (await page.getByRole("button", { name, exact: true }).boundingBox())!;
  const request = await box("Request access in the browser");
  const join = await box("Join Beta");
  // Side by side, or one below the other in a narrow card.
  const apart = Math.max(
    join.x - (request.x + request.width),
    join.y - (request.y + request.height),
  );
  expect(apart).toBeGreaterThanOrEqual(8);
});
