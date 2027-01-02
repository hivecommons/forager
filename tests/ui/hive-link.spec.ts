import { readFileSync } from "node:fs";
import { expect, test } from "./scripted-service.ts";
import type { Page } from "@playwright/test";

// A link that opens Forager at a hive (#798, Part 2): the Hives page asks
// the hive the link names and shows it, as when its address is typed there,
// and the pages on the way to it — Welcome and the consent statement, the
// first time — keep the hive named. The link only points: nothing is
// joined, agreed, started or changed by it.

const BEES = "https://hive.garden.example";
const LINKED = `/choose-hive?hive=${encodeURIComponent(BEES)}`;

// The statement in the app's own words, as ui/consent.html shows it: the
// consent page's test keeps the two the same.
const [, SECTION] = readFileSync("docs/getting-started.md", "utf8").split(/^## \d\. Consent: .+$/m);
const POINTS = [...SECTION.split(/^## /m)[0].matchAll(/^\d\. (.+)$/gm)].map((match) => match[1]);
const CONFIRMATION = SECTION.match(/^\*"(.+)"\*$/m)![1];
const STATEMENT = { points: POINTS, confirmation: CONFIRMATION, statement: 7 };

type Call = [command: string, args: Record<string, unknown> | undefined];
type Script = { calls: Call[]; answers: Record<string, unknown> };

// The Hives page over a scripted service, at the address a link opens. An
// answer that is a text is a failure.
const openHives = async (page: Page, answers: Record<string, unknown> = {}) => {
  await page.addInitScript(
    ({ answers }) => {
      const calls: Call[] = [];
      const all: Record<string, unknown> = {
        default_hub: "https://hub.example",
        list_hub_hives: [],
        joined_hives: [],
        linked_hive_setup: {
          tool: "claude",
          default_tool: "claude",
          model: { model: "claude-opus-5-5", effort: "high" },
          limits: { memory_gb: 4, cpus: 2 },
          default_limits: { memory_gb: 4, cpus: 2 },
          role: "reviewer",
        },
        offered_models: { models: ["claude-opus-5-5"], all_answered: true },
        check_hive_rules: { can_start: true, why: null, accepted_models: [], min_effort: null },
        ...answers,
      };
      Object.assign(window, {
        calls,
        answers: all,
        foragerTest: {
          core: {
            async invoke(command: string, args: Record<string, unknown> = {}) {
              calls.push([command, args]);
              if (typeof all[command] === "string" && command !== "default_hub") throw all[command];
              if (all[command] !== undefined) return all[command];
              throw new Error(`The test has no answer for ${command}`);
            },
          },
          event: { listen: async () => () => {} },
        },
      });
    },
    { answers },
  );
  await page.goto(LINKED);
};

const state = (hive: object | null) => ({
  mode: "Idle",
  reason: null,
  relay: null,
  task: null,
  quota_reserve_percent: 20,
  relay_model: { model: "claude-opus-5-5", effort: "high" },
  setup: { consent: "Ok" },
  hive,
});

// What the consent page reads: the hive chosen, and whether the statement
// was agreed to.
const consentState = (consent: unknown) => ({
  hive: null,
  setup: { consent },
});
const MISSING = { Missing: { fix: "Agree to the statement." } };

const found = {
  name: "garden",
  shown: BEES,
  address: `ws${BEES.slice(4)}/contribute`,
  http: false,
  accepted: false,
  joined: false,
  name_taken: null,
  open_work: 5,
  description: "Bees in a garden.",
};

const calls = async (page: Page, ...commands: string[]) =>
  (await page.evaluate(() => (window as unknown as Script).calls)).filter(([command]) =>
    commands.includes(command),
  );

const linkedSetup = (page: Page) => page.getByRole("region", { name: "Before you start" });

const section = (page: Page) => page.getByRole("region", { name: "Join a hive by its address" });

test("the hive a link named is asked and shown, and joining stays the contributor's act", async ({
  page,
}) => {
  await openHives(page, { find_hive: found });

  await expect(linkedSetup(page).getByRole("heading")).toBeFocused();
  await expect(linkedSetup(page)).toContainText("garden");
  await expect(linkedSetup(page)).toContainText("Opened from its page");
  await expect(linkedSetup(page).getByRole("button", { name: "Join", exact: true })).toBeVisible();
  // The link only points: the hive was asked, and nothing else was done.
  expect(await calls(page, "find_hive", "join_hive", "give_consent")).toEqual([
    ["find_hive", { address: BEES }],
  ]);
});

const previous = { hive_name: "previous", hub_url: "wss://previous.example/contribute" };

test("a joined hive from a link is ready without replacing the saved selection", async ({
  page,
}) => {
  await openHives(page, { get_state: state(previous), find_hive: { ...found, joined: true } });
  await expect(linkedSetup(page).getByRole("button", { name: "Start", exact: true })).toBeEnabled();
  await expect(linkedSetup(page).getByRole("radiogroup", { name: "AI tool" })).toBeVisible();
  await expect(linkedSetup(page).getByLabel("Model", { exact: true })).toHaveValue(
    "claude-opus-5-5",
  );
  expect(await calls(page, "join_hive", "start_contributing", "accept_http")).toEqual([]);
  await page.reload();
  await expect(linkedSetup(page)).toContainText("garden");
  await linkedSetup(page).getByRole("button", { name: "Back to previous" }).click();
  await expect(linkedSetup(page).locator("#chosen-name")).toHaveText("previous");
  expect(await calls(page, "join_hive", "start_contributing", "accept_http")).toEqual([]);
});

test("Start on the linked card chooses that profile before starting it", async ({ page }) => {
  const linked = state({ hive_name: "garden", hub_url: found.address });
  await openHives(page, {
    get_state: state(previous),
    find_hive: { ...found, joined: true },
    join_hive: linked,
    set_relay_model: linked,
    start_contributing: "The test stops after observing the start request.",
  });
  // The hive has answered about the setup the card shows.
  await expect(linkedSetup(page).locator("#linked-rules")).toHaveText(
    "This hive accepts this setup.",
  );
  await linkedSetup(page).getByRole("button", { name: "Start", exact: true }).click();
  await expect
    .poll(() => calls(page, "join_hive", "start_contributing"))
    .toEqual([
      ["join_hive", { hub: found.address, address: found.address, hive: "garden" }],
      ["start_contributing", {}],
    ]);
});

// What the linked card's Start saves before it starts, in order.
const SAVES = ["join_hive", "set_tool", "set_relay_model", "set_limits", "set_relay_role"];

test("choices changed on the linked card are saved for that hive by Start, and used", async ({
  page,
}) => {
  const linked = state({ hive_name: "garden", hub_url: found.address });
  // The service answers with what was saved.
  const onCodex = { ...linked, tool: "codex", relay_model: null };
  const saved = { ...onCodex, relay_model: { model: "gpt-6-codex", effort: "low" } };
  await openHives(page, {
    get_state: state(previous),
    find_hive: { ...found, joined: true },
    join_hive: linked,
    set_tool: onCodex,
    set_relay_model: saved,
    set_limits: saved,
    set_relay_role: { ...saved, relay_role: "scanner" },
    tool_models: ["gpt-6-codex"],
    start_contributing: "The test stops after observing the start request.",
  });
  const card = linkedSetup(page);
  await card.getByRole("radio", { name: /^Codex/ }).click();
  // The model saved for Claude Code is not one for Codex.
  await expect(card.getByLabel("Model", { exact: true })).toHaveValue("");
  await expect(card.locator("#linked-why")).toHaveText("Choose a model for Codex first.");
  await card.getByLabel("Model", { exact: true }).fill("gpt-6-codex");
  await expect(card.locator("#linked-why")).toHaveText("");
  await card.getByLabel("Effort", { exact: true }).selectOption("low");
  await card.getByLabel("Memory limit", { exact: true }).selectOption("8");
  await card.getByLabel("Agent role (optional)").fill("Scanner");
  // The hive has answered about the setup the card shows now.
  await expect(card.locator("#linked-rules")).toHaveText("This hive accepts this setup.");
  // Nothing is saved before Start.
  expect(await calls(page, ...SAVES, "start_contributing")).toEqual([]);

  await card.getByRole("button", { name: "Start", exact: true }).click();
  await expect
    .poll(async () => (await calls(page, ...SAVES, "start_contributing")).at(-1))
    .toEqual(["start_contributing", {}]);
  const made = await calls(page, ...SAVES);
  expect(made.slice(0, 5)).toEqual([
    ["join_hive", { hub: found.address, address: found.address, hive: "garden" }],
    ["set_tool", { hive: "garden", tool: "codex" }],
    ["set_relay_model", { hive: "garden", model: "gpt-6-codex", effort: "low" }],
    ["set_limits", { hive: "garden", limits: { memory_gb: 8, cpus: 2 } }],
    ["set_relay_role", { role: "scanner" }],
  ]);
  // What the start itself saves is what the card showed.
  for (const [command, args] of made.slice(5)) {
    expect(command).toBe("set_relay_model");
    expect(args).toEqual({ hive: "garden", model: "gpt-6-codex", effort: "low" });
  }
});

test("the linked card explains its choices in the words of the chosen hive's card", async ({
  page,
}) => {
  await openHives(page, {
    get_state: state(previous),
    find_hive: { ...found, joined: true },
    tool_models: [],
  });
  const card = linkedSetup(page);
  const limits = card.locator("#linked-limits-hint");
  await expect(limits).toHaveText(
    "The AI tool, model, effort and limits you choose here are saved for this hive only. The defaults are in Preferences. The limits are for each relay: a task that needs more memory is stopped.",
    { useInnerText: true },
  );
  await expect(limits.getByRole("link", { name: "defaults" })).toHaveAttribute(
    "href",
    "preferences.html",
  );
  const role = card.locator("#linked-role-hint");
  await expect(role).toContainText("Leave this empty to take general work.");
  const own = await page.locator("#role-hint").textContent();
  expect(await role.textContent()).toBe(own);
  await expect(card.getByRole("link", { name: "Run more than one relay" })).toHaveAttribute(
    "href",
    "relays.html",
  );
  await expect(card.getByLabel("Memory limit", { exact: true })).toHaveAccessibleDescription(
    /saved for this hive only/,
  );
  await expect(card.getByLabel("Agent role (optional)")).toHaveAccessibleDescription(
    /general work/,
  );

  // Bob chooses its model and effort itself, so there is none to save.
  await card.getByRole("radio", { name: /^Bob/ }).click();
  await expect(limits).toHaveText(/^The AI tool and limits you choose here/, {
    useInnerText: true,
  });

  // The texts are under the buttons: Start stays in view in a low window.
  await page.setViewportSize({ width: 1280, height: 600 });
  await page.evaluate(() => window.scrollTo(0, 0));
  await expect(card.getByRole("button", { name: "Start", exact: true })).toBeInViewport({
    ratio: 1,
  });
});

test("the linked card keeps its choices and texts when a relay that worked stops", async ({
  page,
}) => {
  await openHives(page, {
    get_state: state(previous),
    find_hive: { ...found, joined: true },
  });
  const card = linkedSetup(page);
  await card.getByLabel("Agent role (optional)").fill("scanner");
  // A relay is started and stopped elsewhere, as another tab can do.
  await page.evaluate(async () => {
    const { page: shown, renderSetup } = await import("/choose-hive.js" as string);
    const idle = shown.state;
    shown.state = { ...idle, relay: { status: "running" } };
    renderSetup();
    shown.state = idle;
    renderSetup();
  });
  await expect(card.getByLabel("Agent role (optional)")).toHaveValue("scanner");
  await expect(card.locator("#linked-limits-hint")).toBeVisible();
});

test("waiting for the hive's answer is not shown as an error, and a refusal is", async ({
  page,
}) => {
  await openHives(page, {
    get_state: state(previous),
    find_hive: { ...found, joined: true },
  });
  const card = linkedSetup(page);
  await expect(card.locator("#linked-rules")).toHaveText("This hive accepts this setup.");
  // From now on the hive answers only when the test says so.
  await page.evaluate(() => {
    const test = window as unknown as {
      answer: (value: unknown) => void;
      foragerTest: { core: { invoke: Function } };
    };
    const real = test.foragerTest.core.invoke;
    test.foragerTest.core.invoke = (command: string, args: unknown) =>
      command === "check_hive_rules"
        ? new Promise((done) => (test.answer = done))
        : real(command, args);
  });
  await card.getByLabel("Effort", { exact: true }).selectOption("low");
  const why = card.locator("#linked-why");
  await expect(why).toHaveText("Asking the hive about its rules…");
  await expect(why).not.toHaveClass(/text-danger/);
  await page.evaluate(() =>
    (window as unknown as { answer: (value: unknown) => void }).answer({
      can_start: false,
      why: "This hive does not accept low effort.",
      accepted_models: [],
      min_effort: null,
    }),
  );
  await expect(why).toHaveText("This hive does not accept low effort.");
  await expect(why).toHaveClass(/text-danger/);
});

test("choices changed on the linked card are dropped by Back", async ({ page }) => {
  await openHives(page, {
    get_state: state(previous),
    find_hive: { ...found, joined: true },
  });
  const card = linkedSetup(page);
  await card.getByRole("radio", { name: /^Codex/ }).click();
  await card.getByLabel("Model", { exact: true }).fill("gpt-6-codex");
  await card.getByLabel("Agent role (optional)").fill("scanner");
  await card.getByRole("button", { name: "Back to previous" }).click();
  await expect(card.locator("#chosen-name")).toHaveText("previous");
  expect(await calls(page, ...SAVES, "start_contributing")).toEqual([]);

  // The link again shows what is saved for the hive, not what was dropped.
  await page.goto(LINKED);
  await expect(card.getByLabel("Model", { exact: true })).toHaveValue("claude-opus-5-5");
  await expect(card.getByLabel("Agent role (optional)")).toHaveValue("reviewer");
  await expect(card.getByRole("radio", { checked: true })).toHaveAccessibleName(/^Claude Code/);
});

test("Start on the linked card says what is missing, and chooses nothing", async ({ page }) => {
  await openHives(page, {
    get_state: state(previous),
    find_hive: { ...found, joined: true },
    linked_hive_setup: {
      tool: "claude",
      default_tool: "claude",
      model: null,
      limits: {},
      role: null,
    },
  });
  const card = linkedSetup(page);
  await card.getByRole("button", { name: "Start", exact: true }).click();
  await expect(card.locator("#linked-note")).toHaveText("Choose a model for Claude Code first.");
  expect(await calls(page, ...SAVES, "start_contributing")).toEqual([]);
});

test("a model the linked hive refuses is said on the card, and Start changes nothing", async ({
  page,
}) => {
  const refusal =
    'Model "no-such-model" is not accepted by this hive. It accepts: claude-opus-5-5.';
  await openHives(page, {
    get_state: state(previous),
    find_hive: { ...found, joined: true },
    check_hive_rules: {
      can_start: false,
      why: refusal,
      accepted_models: ["claude-opus-5-5"],
      min_effort: null,
    },
  });
  const card = linkedSetup(page);
  await card.getByLabel("Model", { exact: true }).fill("no-such-model");
  // The card asked the hive about the model it shows.
  await expect
    .poll(async () => (await calls(page, "check_hive_rules")).at(-1))
    .toEqual([
      "check_hive_rules",
      { hive: "garden", model: "no-such-model", effort: "high", tool: "claude" },
    ]);
  await expect(card.locator("#linked-why")).toHaveText(refusal);
  await expect(card.locator("#linked-rules")).toHaveText("This hive accepts: claude-opus-5-5.");
  await card.getByRole("button", { name: "Start", exact: true }).click();
  await expect(card.locator("#linked-note")).toHaveText(refusal);
  // Nothing was chosen, saved or started.
  expect(await calls(page, ...SAVES, "start_contributing")).toEqual([]);
});

test("a linked hive whose saved AI tool is not the card's says so, and Start changes nothing", async ({
  page,
}) => {
  await openHives(page, {
    get_state: state(previous),
    find_hive: { ...found, joined: true },
    joined_hives: [
      { name: "garden", hub: found.address, active: true, disabled: false, own_tools: ["omp"] },
    ],
  });
  const card = linkedSetup(page);
  // The tiles name the saved tool, and the card says it keeps the relay from
  // running the one shown.
  await expect(card.getByRole("radio", { name: /^Oh My Pi/ })).toBeVisible();
  const refusal =
    "This hive is saved in hivectl with Oh My Pi, so its own relay cannot run Claude Code. Add a relay for Claude Code, or choose Oh My Pi above.";
  await expect(card.locator("#linked-why")).toHaveText(refusal);
  await expect(card.locator("#linked-rules")).toHaveText("");
  await card.getByRole("button", { name: "Start", exact: true }).click();
  await expect(card.locator("#linked-note")).toHaveText(refusal);
  // Nothing was chosen, saved or started.
  expect(await calls(page, ...SAVES, "start_contributing")).toEqual([]);
});

test("changing one limit on the linked card leaves the other following the default", async ({
  page,
}) => {
  const linked = state({ hive_name: "garden", hub_url: found.address });
  await openHives(page, {
    get_state: state(previous),
    find_hive: { ...found, joined: true },
    join_hive: linked,
    set_limits: linked,
    // Start saves the model the chosen hive's card shows before it starts.
    set_relay_model: linked,
    linked_hive_setup: {
      tool: "claude",
      default_tool: "claude",
      model: { model: "claude-opus-5-5", effort: "high" },
      limits: {},
      default_limits: { memory_gb: 4, cpus: 2 },
      role: null,
    },
    start_contributing: "The test stops after observing the start request.",
  });
  const card = linkedSetup(page);
  // The hive has no limit of its own, so both follow the defaults.
  await expect(card.getByLabel("Memory limit", { exact: true })).toHaveValue("");
  await card.getByLabel("Memory limit", { exact: true }).selectOption("8");
  await expect(card.locator("#linked-rules")).toHaveText("This hive accepts this setup.");
  await card.getByRole("button", { name: "Start", exact: true }).click();
  // Only the memory limit is saved: the CPU limit still follows the default,
  // also when that changes later.
  await expect
    .poll(() => calls(page, "join_hive", "set_limits", "start_contributing"))
    .toEqual([
      ["join_hive", { hub: found.address, address: found.address, hive: "garden" }],
      ["set_limits", { hive: "garden", limits: { memory_gb: 8 } }],
      ["start_contributing", {}],
    ]);
});

test("the linked hive that is the chosen one has no button back to itself", async ({ page }) => {
  await openHives(page, {
    get_state: state({ hive_name: "garden", hub_url: found.address }),
    find_hive: { ...found, joined: true },
  });
  await expect(page.locator("#chosen-badge")).toHaveText("Opened from its page");
  await expect(page.getByRole("button", { name: /^Back to/ })).toHaveCount(0);
});

test("a joined hive from a link cannot start while another hive is working", async ({ page }) => {
  await openHives(page, {
    get_state: { ...state(previous), relay: { status: "running" } },
    find_hive: { ...found, joined: true },
  });
  await expect(linkedSetup(page)).toContainText(
    "You came from this hive's page, but Forager is working for previous and goes on with it. To work for garden, stop contributing first, on the Status page.",
  );
  const status = linkedSetup(page).getByRole("link", { name: "Go to Status" });
  await expect(status).toBeVisible();
  // There is room between the link and the button beside it.
  const back = await linkedSetup(page)
    .getByRole("button", { name: "Back to previous" })
    .boundingBox();
  const link = (await status.boundingBox())!;
  expect(Math.abs(link.x - (back!.x + back!.width))).toBeGreaterThanOrEqual(8);
  await expect(linkedSetup(page).getByRole("button", { name: "Start", exact: true })).toHaveCount(
    0,
  );
  expect(await calls(page, "join_hive", "start_contributing")).toEqual([]);
});

test("a linked hive that requires access offers the request first", async ({ page }) => {
  await openHives(page, {
    get_state: state(previous),
    find_hive: found,
    list_hub_hives: [{ name: "garden", hub_url: found.address, needs_access: true }],
  });
  await expect(
    linkedSetup(page).getByRole("button", { name: "Request access in the browser" }),
  ).toBeVisible();
  await expect(linkedSetup(page).getByRole("button", { name: "Join", exact: true })).toHaveCount(0);
});

test("a link whose hive does not answer gets the page's message, and nothing else happens", async ({
  page,
}) => {
  await openHives(page, { find_hive: "That address did not answer." });

  await expect(section(page).locator("#address-note")).toHaveText(
    "The link did not lead to a hive: That address did not answer.",
  );
  await expect(section(page).locator("#address-note")).toHaveClass(/text-danger/);
  await expect(section(page).getByRole("button", { name: "Join", exact: true })).toHaveCount(0);
  expect(await calls(page, "join_hive", "give_consent")).toEqual([]);
});

test("the message of a link that fails is in view, below a long list of hives", async ({
  page,
}) => {
  const hives = Array.from({ length: 40 }, (_, at) => ({
    name: `hive-${at}`,
    title: null,
    description: "Works on one thing.",
    open_work: 3,
    hub_url: `wss://hive-${at}.example/contribute`,
    org: null,
    repository: `example/hive-${at}`,
    online: true,
    needs_access: false,
    joined: false,
  }));
  await openHives(page, {
    get_state: state(null),
    list_hub_hives: hives,
    find_hive: "That address did not answer.",
  });

  const message = section(page).locator("#address-note");
  await expect(message).toHaveText(/^The link did not lead to a hive: /);
  await expect(message).toBeInViewport({ ratio: 1 });
  // The list is what pushes the message out of view.
  expect(await page.evaluate(() => window.scrollY)).toBeGreaterThan(0);
});

test("a page no link reached asks nothing", async ({ page }) => {
  await openHives(page, { find_hive: found });
  await page.goto("/choose-hive");

  expect(await calls(page, "find_hive")).toEqual([]);
});

// The consent page with a scripted service, at the address the Welcome page
// of a link leads to.
const openConsent = async (
  page: Page,
  answers: Record<string, unknown> = {},
  address = `/consent?from=welcome&hive=${encodeURIComponent(BEES)}`,
) => {
  await page.addInitScript(
    ({ answers }) => {
      const calls: Call[] = [];
      const all: Record<string, unknown> = answers;
      Object.assign(window, {
        calls,
        foragerTest: {
          core: {
            async invoke(command: string, args: Record<string, unknown> = {}) {
              calls.push([command, args]);
              if (typeof all[command] === "string") throw all[command];
              if (all[command] !== undefined) return all[command];
              throw new Error(`The test has no answer for ${command}`);
            },
          },
          event: { listen: async () => () => {} },
        },
      });
    },
    { answers: { consent_statement: STATEMENT, get_state: consentState(MISSING), ...answers } },
  );
  await page.goto(address);
};

test("the statement comes first, and the hive is still named after it", async ({ page }) => {
  // Where the page leads, kept as the address it asked for: the test's
  // server redirects the `.html` address and drops its query string, so the
  // navigation is stopped here and read instead.
  const opened: string[] = [];
  await page.route(/\/(choose-hive|first-run)/, async (route) => {
    const asked = route.request().url();
    opened.push(new URL(asked).pathname + new URL(asked).search);
    await route.abort();
  });
  await openConsent(page, { give_consent: consentState("Ok") });
  const bar = page.locator(".action-bar");

  await page.getByRole("checkbox", { name: CONFIRMATION, exact: true }).check();
  await bar.getByRole("button", { name: "Continue", exact: true }).click();
  await expect.poll(() => opened).toContain(`/choose-hive.html?hive=${encodeURIComponent(BEES)}`);

  // Back, without agreeing, leads to Welcome with the hive still named.
  await page.goto(`/consent?from=welcome&hive=${encodeURIComponent(BEES)}`);
  await page.getByRole("button", { name: "Back", exact: true }).click();
  await expect.poll(() => opened).toContain(`/first-run.html?hive=${encodeURIComponent(BEES)}`);
});

// The Welcome page with a scripted service whose checks all pass.
const openWelcome = async (page: Page, address: string) => {
  await page.addInitScript((initial) => {
    const calls: Call[] = [];
    Object.assign(window, {
      calls,
      foragerTest: {
        core: {
          async invoke(command: string, args: Record<string, unknown> = {}) {
            calls.push([command, args]);
            switch (command) {
              case "get_state":
                return initial;
              case "run_setup_checks_cmd":
                return {
                  container_runtime: "Ok",
                  hivectl: "Ok",
                  github_signin: "Ok",
                  claude_signin: "Ok",
                  github_browser_signin: true,
                  claude_browser_signin: true,
                };
              default:
                throw new Error(`The test has no answer for ${command}`);
            }
          },
        },
        event: { listen: async () => () => {} },
      },
    });
  }, state(null));
  await page.goto(address);
};

test("Welcome passes the hive on to the page that comes after it", async ({ page }) => {
  await openWelcome(page, `/first-run?hive=${encodeURIComponent(BEES)}`);
  const goOn = page.getByRole("button", { name: "Continue" });
  await expect(goOn).toBeEnabled();

  await goOn.click();
  await expect
    .poll(() => calls(page, "proceed_to_consent"))
    .toEqual([["proceed_to_consent", { hive: BEES }]]);
});

test("Welcome without a link asks for the page as it did before", async ({ page }) => {
  await openWelcome(page, "/first-run");
  const goOn = page.getByRole("button", { name: "Continue" });
  await expect(goOn).toBeEnabled();

  await goOn.click();
  await expect.poll(() => calls(page, "proceed_to_consent")).toEqual([["proceed_to_consent", {}]]);
});

test("a hive that fails once is asked again from the card, and Start goes on once it answers", async ({
  page,
}) => {
  await openHives(page, {
    get_state: state(previous),
    find_hive: { ...found, joined: true },
    check_hive_rules: "the hive is away",
  });
  const card = linkedSetup(page);
  await expect(card.locator("#linked-why")).toHaveText(
    "Could not check the hive's rules: the hive is away",
  );
  const again = card.getByRole("button", { name: "Try again" });
  await expect(again).toBeVisible();
  // The hive answers from now on.
  await page.evaluate(() => {
    (window as unknown as { answers: Record<string, unknown> }).answers.check_hive_rules = {
      can_start: true,
      why: null,
      accepted_models: [],
      min_effort: null,
    };
  });
  const before = (await calls(page, "check_hive_rules")).length;
  await again.click();
  await expect(card.locator("#linked-rules")).toHaveText("This hive accepts this setup.");
  await expect(card.locator("#linked-why")).toHaveText("");
  await expect(again).toBeHidden();
  expect((await calls(page, "check_hive_rules")).length).toBe(before + 1);
});

test("Start pressed right after typing a model waits for the hive's answer and then starts", async ({
  page,
}) => {
  const linked = state({ hive_name: "garden", hub_url: found.address });
  await openHives(page, {
    get_state: state(previous),
    find_hive: { ...found, joined: true },
    join_hive: linked,
    // Start saves the model typed on the card before it starts.
    set_relay_model: linked,
    start_contributing: "The test stops after observing the start request.",
  });
  const card = linkedSetup(page);
  await expect(card.locator("#linked-rules")).toHaveText("This hive accepts this setup.");
  // The hive is slow to answer from now on.
  await page.evaluate(() => {
    const core = (window as unknown as { foragerTest: { core: { invoke: Function } } }).foragerTest
      .core;
    const real = core.invoke;
    core.invoke = async (command: string, args: unknown) => {
      if (command === "check_hive_rules") await new Promise((done) => setTimeout(done, 800));
      return real(command, args);
    };
  });
  await card.getByLabel("Model", { exact: true }).fill("claude-sonnet-5-5");
  await card.getByRole("button", { name: "Start", exact: true }).click();
  // One press is enough: the hive is asked about the typed model first, and
  // only then is the hive joined and started.
  await expect
    .poll(async () => (await calls(page, "start_contributing")).length, { timeout: 15000 })
    .toBe(1);
  const order = (await calls(page, "check_hive_rules", "join_hive", "start_contributing")).map(
    ([command, args]) => (command === "check_hive_rules" ? `${command} ${args?.model}` : command),
  );
  expect(order.indexOf("check_hive_rules claude-sonnet-5-5")).toBeGreaterThanOrEqual(0);
  expect(order.indexOf("check_hive_rules claude-sonnet-5-5")).toBeLessThan(
    order.indexOf("join_hive"),
  );
  expect(order.indexOf("join_hive")).toBeLessThan(order.indexOf("start_contributing"));
  // Joining closes the linked card, and no text about asking stays.
  await expect(page.locator("#linked-note")).not.toContainText("Asking the hive");
});

test("typing a model asks the hive once, after the typing", async ({ page }) => {
  await openHives(page, {
    get_state: state(previous),
    find_hive: { ...found, joined: true },
  });
  const card = linkedSetup(page);
  await expect(card.locator("#linked-rules")).toHaveText("This hive accepts this setup.");
  const before = (await calls(page, "check_hive_rules")).length;
  await card.getByLabel("Model", { exact: true }).pressSequentially("no-such-model");
  await expect.poll(async () => (await calls(page, "check_hive_rules")).length).toBe(before + 1);
});
