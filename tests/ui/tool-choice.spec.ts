import { expect, test } from "./scripted-service.ts";
import type { Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";
import { expectTool, expectToolEnabled, onTiles, pickTool } from "./ai-tool-field";

// Choosing another AI tool than Claude Code: the AI tool list on the Welcome, Hives
// and Preferences pages, and the note on "Your relays".

const WINDOW = { width: 800, height: 600 };
const SMALLEST = { width: 600, height: 500 };
const agyNote =
  "agy needs a Google sign-in in a terminal, once for each relay. After Start, the Status page shows how.";

const opus = { model: "claude-opus-5-5", effort: "high" };
const helium = { model: "gemini-helium-medium", effort: "medium" };
const claude = {
  mode: "Idle",
  reason: null,
  relay: null,
  task: null,
  quota: null,
  hive: { hub_url: "https://bees.example", hive_name: "bees" },
  quota_reserve_percent: 20,
  tool: "claude",
  relay_model: opus,
  hive_model: opus,
  default_model: { model: "", effort: "" },
  relay_role: null,
  setup: { consent: "Ok" },
};
const relay = { hive_name: "bees", status: "draining", isolation: "podman", version: "6.0.0" };
const agy = { ...claude, tool: "agy", relay_model: helium, hive_model: helium };
const sol = { model: "gpt-6.2-sol", effort: "high" };
const codex = { ...claude, tool: "codex", relay_model: sol, hive_model: sol };

// A page with a scripted service that has `state`. Claude Code is not signed
// in. Choosing a tool answers with the model saved for it. Every call is kept
// in `window.calls`.
const open = async (page: Page, url: string, state: object, size = WINDOW) => {
  await page.setViewportSize(size);
  await page.addInitScript(
    ({ state, tools }) => {
      let now: Record<string, unknown> = { ...state };
      const calls: [string, unknown][] = [];
      const handlers: Record<string, (event: { payload: unknown }) => void> = {};
      const accepted: Record<string, string[]> = {
        claude: ["claude-opus-5-5"],
        agy: ["gemini-helium-high"],
        codex: ["gpt-6.3-astra", "gpt-5.5"],
      };
      const run = (command: string, args: Record<string, string>) => {
        switch (command) {
          case "get_state":
            return now;
          case "set_tool":
            now = tools[args.tool];
            return now;
          case "set_relay_model":
            now = { ...now, hive_model: { model: args.model, effort: args.effort } };
            return now;
          case "set_default_model":
            now = { ...now, default_model: { model: args.model, effort: args.effort } };
            return now;
          case "tool_models":
            return accepted[now.tool as string];
          case "run_setup_checks_cmd":
            return {
              container_runtime: "Ok",
              hivectl: "Ok",
              github_signin: "Ok",
              claude_signin: { Missing: { fix: "Sign in to Claude Code in your browser." } },
              github_browser_signin: true,
              claude_browser_signin: true,
            };
          case "offered_models":
            return { models: accepted[args.tool ?? (now.tool as string)], all_answered: true };
          case "check_hive_rules":
            return {
              can_start: args.model !== "",
              why: null,
              accepted_models: [],
              min_effort: null,
            };
          case "default_hub":
            return "https://hub.example";
          case "list_hub_hives":
            return [];
          case "joined_hives":
            return [
              {
                name: "bees",
                hub: "https://bees.example",
                active: true,
                disabled: false,
                relays: ["scan"],
                relay_tools: { scan: "codex" },
              },
            ];
          case "add_relay":
            return now;
          case "build_commit":
            return null;
          case "plugin:app|version":
            return "1.2.3";
          default:
            throw new Error(`The test has no answer for ${command}`);
        }
      };
      Object.assign(window, {
        calls,
        handlers,
        foragerTest: {
          core: {
            Channel: class {
              close() {}
            },
            async invoke(command: string, args: Record<string, string> = {}) {
              calls.push([command, args]);
              return run(command, args);
            },
          },
          event: {
            async listen(event: string, handler: (event: { payload: unknown }) => void) {
              handlers[event] = handler;
              return () => {};
            },
          },
        },
      });
    },
    { state, tools: { claude, agy, codex } as Record<string, Record<string, unknown>> },
  );
  await page.goto(url);
};

const COMMAND = "codex login --device-auth";

const tool = (page: Page) => page.getByLabel("AI tool", { exact: true });
const model = (page: Page) => page.locator("#model");
const effort = (page: Page) => page.getByLabel("Effort");
const asked = (page: Page, command: string) =>
  page.evaluate(
    (command) =>
      (window as unknown as { calls: [string, unknown][] }).calls
        .filter(([name]) => name === command)
        .map(([, args]) => args),
    command,
  );

test("Welcome does not ask for Claude Code when agy is the tool", async ({ page }) => {
  await open(page, "/first-run", claude);
  const go = page.getByRole("button", { name: "Continue" });
  await expectTool(page, "claude");
  await expect(page.locator("#continue-hint")).toHaveText("Step 4 of 4: Claude Code sign-in.");
  await expect(go).toBeDisabled();

  await pickTool(page, "agy");
  await expect(page.getByRole("heading", { name: "agy sign-in" })).toBeVisible();
  await expect(page.getByRole("heading", { name: "Claude Code sign-in" })).toBeHidden();
  await expect(go).toBeEnabled();
  expect(await asked(page, "set_tool")).toEqual([{ tool: "agy" }]);

  await pickTool(page, "claude");
  await expect(go).toBeDisabled();
});

test("Hives shows the models and the effort of the tool, without asking for consent again", async ({
  page,
}) => {
  await open(page, "/choose-hive", claude);
  await expect(model(page)).toHaveValue("claude-opus-5-5");
  await expect(effort(page)).toBeEnabled();
  const start = page.getByRole("button", { name: "Start", exact: true });
  await expect(start).toBeEnabled();

  await pickTool(page, "agy");
  await expect(model(page)).toHaveValue("gemini-helium-medium");
  await expect(model(page).locator("option")).toHaveText([
    "Choose a model",
    "gemini-helium-high",
    "gemini-helium-medium",
    "Another model…",
  ]);
  // The effort is part of an agy model's name.
  await expect(effort(page)).toHaveValue("medium");
  await expect(effort(page)).toBeDisabled();
  await model(page).selectOption("gemini-helium-high");
  await expect(effort(page)).toHaveValue("high");
  await expect(page.locator("#tool-sign-in")).toContainText(agyNote);
  // The agreement covers every AI tool.
  await expect(start).toBeEnabled();

  await pickTool(page, "claude");
  await expect(model(page)).toHaveValue("claude-opus-5-5");
  await expect(effort(page)).toBeEnabled();
  await expect(start).toBeEnabled();
});

test("Preferences leads to the statement while it is not agreed to", async ({ page }) => {
  const consent = { Missing: { fix: "Agree to the statement." } };
  await open(page, "/preferences", { ...claude, setup: { consent } });
  await expect(page.locator("#tool-consent")).toBeVisible();
  await expect(page.locator("#tool-consent a")).toHaveAttribute("href", "consent.html");
});

test("Preferences saves the tool, and a model with the effort in its name", async ({ page }) => {
  await open(page, "/preferences", claude);
  await expectTool(page, "claude");
  await expect(page.locator("#checks-desc")).toHaveText("Not ready: Claude Code sign-in.");
  await pickTool(page, "agy");
  await expect(page.locator("#tool-status")).toHaveText("Saved.");
  await expect(page.locator("#tool-sign-in")).toContainText(agyNote);
  await expect(page.locator("#tool-consent")).toBeHidden();
  await expect(page.locator("#tool-desc")).not.toContainText("agreement");
  await expect(page.locator("#checks-desc")).toHaveText("All three are ready.");
  await model(page).selectOption("gemini-helium-high");
  await expect(page.locator("#model-status")).toContainText("Saved as the default.");
  expect(await asked(page, "set_default_model")).toEqual([
    { model: "gemini-helium-high", effort: "high" },
  ]);
});

for (const url of ["/first-run", "/choose-hive", "/preferences"])
  test(`the tool cannot be changed on ${url} while a relay runs`, async ({ page }) => {
    await open(page, url, { ...agy, relay: { ...relay, status: "working" } });
    await expectTool(page, "agy");
    await expectToolEnabled(page, false);
  });

test("a relay added on Your relays has its own tool", async ({ page }) => {
  await open(page, "/relays", claude);
  await expect(page.locator('[data-relay="scan"]')).toContainText("Codex (OpenAI)");
  await expect(page.locator('[data-relay="scan"]')).toContainText("Not started by Forager");
  await expectTool(page, "claude");
  await expect(model(page)).toHaveValue("claude-opus-5-5");

  await pickTool(page, "codex");
  await expect(page.locator("#tool-sign-in code")).toHaveText(COMMAND);
  await expect(model(page).locator("option")).toHaveText([
    "Choose a model",
    "gpt-6.3-astra",
    "gpt-5.5",
    "Another model…",
  ]);
  await expect(model(page)).toHaveValue("");
  await model(page).selectOption("gpt-5.5");
  await page.getByLabel("Name", { exact: true }).fill("docs");
  await page.getByRole("button", { name: "Add relay" }).click();
  await expect(page.locator("#status")).toHaveText("Added docs. Choose Start to run it.");
  const choice = { model: "gpt-5.5", effort: "high", tool: "codex" };
  expect((await asked(page, "check_hive_rules")).at(-1)).toEqual({ hive: "bees", ...choice });
  expect(await asked(page, "add_relay")).toEqual([{ name: "docs", role: null, ...choice }]);
  // The tool Forager lends stays what it was.
  expect(await asked(page, "set_tool")).toEqual([]);

  // The name of an agy model says its effort.
  await pickTool(page, "agy");
  await model(page).selectOption("gemini-helium-high");
  await expect(effort(page)).toBeDisabled();
});

for (const url of ["/first-run", "/choose-hive", "/preferences"])
  test(`${url} has every AI tool in one list and says how to sign in`, async ({ page }) => {
    await open(page, url, claude);
    await expectToolEnabled(page, true);
    if (onTiles(page))
      await expect(page.locator("#tool .tool-tile-name")).toHaveText([
        "Antigravity",
        "Bob",
        "Claude Code",
        "Cline",
        "Codex",
        "GitHub Copilot",
        "Goose",
        "LiteLLM",
        "llm-d",
        "Oh My Pi",
        "OpenHands",
        "OpenRouter",
        "Pi",
        "vLLM",
      ]);
    else
      await expect(tool(page).locator("option")).toHaveText([
        "Claude Code",
        "agy (Google Antigravity)",
        "Bob",
        "Cline",
        "Codex (OpenAI)",
        "GitHub Copilot",
        "Goose",
        "LiteLLM",
        "llm-d",
        "Oh My Pi",
        "OpenHands",
        "OpenRouter",
        "Pi",
        "vLLM",
      ]);
    if (!onTiles(page)) await expect(tool(page).locator("optgroup")).toHaveCount(0);
    const box = page.locator("#tool-sign-in");
    await expect(box).toBeHidden();

    await pickTool(page, "codex");
    await expect(box).toContainText("Codex uses your ChatGPT sign-in on this computer.");
    await expect(box.locator("code")).toHaveText(COMMAND);
    await page.evaluate(() => {
      const writeText = async (text: string) => void Object.assign(window, { copied: text });
      Object.defineProperty(navigator, "clipboard", { value: { writeText } });
    });
    await box.getByRole("button", { name: "Copy" }).click();
    await expect(box.getByRole("status")).toHaveText("Copied.");
    expect(await page.evaluate(() => (window as unknown as { copied: string }).copied)).toBe(
      COMMAND,
    );
    // A new state from the service does not take the answer away.
    await push(page, codex);
    await expect(box.getByRole("status")).toHaveText("Copied.");

    await pickTool(page, "claude");
    await expect(box).toBeHidden();
  });

test("Welcome shows Codex's own sign-in in place of Claude Code's", async ({ page }) => {
  await open(page, "/first-run", codex);
  await expect(page.getByRole("heading", { name: "4. Codex sign-in" })).toBeVisible();
  await expect(page.getByRole("heading", { name: "Claude Code sign-in" })).toBeHidden();
  await expect(page.locator("#check-tool-status")).toHaveText("In a terminal");
  await expect(page.getByRole("button", { name: "Continue" })).toBeEnabled();
});

// The tools that are signed in to in their own program, by the command.
for (const [name, heading, command, says] of [
  ["cline", "4. Cline sign-in", "cline auth", "uses the API key you set up in it"],
  ["goose", "4. Goose sign-in", "goose configure", "uses the ChatGPT plan you set up in it"],
  ["omp", "4. Oh My Pi sign-in", "omp", "uses the plan or account you signed in to in it"],
  ["openhands", "4. OpenHands sign-in", "openhands", "uses the provider and API key you set up"],
])
  test(`${name} is signed in to in its own program`, async ({ page }) => {
    await open(page, "/first-run", { ...codex, tool: name });
    await expect(page.getByRole("heading", { name: heading })).toBeVisible();
    await expect(page.locator("#check-tool-status")).toHaveText("In a terminal");
    await expect(page.getByRole("button", { name: "Continue" })).toBeEnabled();
    for (const url of ["/first-run", "/choose-hive", "/preferences"]) {
      await page.goto(url);
      await expectTool(page, name);
      await expect(page.locator("#tool-sign-in")).toContainText(says);
      await expect(page.locator("#tool-sign-in code")).toHaveText(command);
    }
  });

test("Welcome asks for no second sign-in for GitHub Copilot", async ({ page }) => {
  await open(page, "/first-run", { ...codex, tool: "copilot" });
  await expect(page.getByRole("heading", { name: "4. Copilot sign-in" })).toBeVisible();
  await expect(page.locator("#check-tool-status")).toHaveText("Same as step 3");
  const box = page.locator("#tool-sign-in");
  await expect(box).toContainText("Copilot uses the GitHub account Forager works with");
  await expect(box.locator("code")).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Continue" })).toBeEnabled();
});

for (const url of ["/choose-hive", "/preferences"])
  test(`${url} has Codex's models when Codex is the tool`, async ({ page }) => {
    // Preferences has the saved default in its list, Hives the hive's own.
    await open(page, url, url === "/preferences" ? { ...codex, default_model: sol } : codex);
    await expect(model(page).locator("option", { hasText: "gpt" })).toHaveText([
      "gpt-6.3-astra",
      "gpt-5.5",
      "gpt-6.2-sol",
    ]);
    await expect(model(page).locator("option", { hasText: "claude" })).toHaveCount(0);
    await expect(effort(page)).toBeEnabled();
  });

const views = [
  ["welcome with Codex", "/first-run", codex],
  ["hives with Codex", "/choose-hive", codex],
  ["preferences with Codex", "/preferences", codex],
  ["welcome with agy", "/first-run", agy],
  ["hives with agy", "/choose-hive", agy],
  ["preferences with agy", "/preferences", agy],
  ["relays with agy", "/relays", agy],
  ["relays with Codex", "/relays", codex],
  ["welcome with Copilot", "/first-run", { ...codex, tool: "copilot" }],
] as const;

for (const [name, url, state] of views)
  for (const colorScheme of ["light", "dark"] as const)
    test(`${name} fits the window and is accessible, ${colorScheme}`, async ({ page }) => {
      await page.emulateMedia({ colorScheme });
      for (const size of [WINDOW, SMALLEST]) {
        await open(page, url, state, size);
        await expect(page.getByText(/agy|Codex/).first()).toBeAttached();
        const sideways = await page.evaluate(() =>
          [document.documentElement, ...document.querySelectorAll("main, .window-body")]
            .filter((el) => el.scrollWidth > el.clientWidth)
            .map((el) => el.className),
        );
        expect(sideways).toEqual([]);
        const { violations } = await new AxeBuilder({ page }).analyze();
        expect(violations.map((violation) => violation.id)).toEqual([]);
      }
    });

// The service sends a new state.
const push = (page: Page, state: object) =>
  page.evaluate((payload) => {
    type Handlers = Record<string, (event: { payload: unknown }) => void>;
    (window as unknown as { handlers: Handlers }).handlers["forager://state"]({ payload });
  }, state);

// Has the scripted service answer `command` only when `answer` says how.
const hold = (page: Page, command: string) =>
  page.evaluate((command) => {
    const { core } = window.foragerTest;
    const invoke = core.invoke;
    const held = new Promise((resolve) =>
      Object.assign(window, { [`answer_${command}`]: resolve }),
    );
    core.invoke = async <T>(name: string, args?: Record<string, unknown>): Promise<T> => {
      if (name !== command) return invoke<T>(name, args);
      const answer = await held;
      return answer === "as scripted" ? invoke<T>(name, args) : (answer as T);
    };
  }, command);
const answer = (page: Page, command: string, value: unknown) =>
  page.evaluate(
    ([name, value]) =>
      (window as unknown as Record<string, (value: unknown) => void>)[name as string](value),
    [`answer_${command}`, value],
  );

test("the AI tool list on Welcome waits for a running sign-in", async ({ page }) => {
  await open(page, "/first-run", claude);
  await hold(page, "sign_in_github");
  await page.getByRole("button", { name: "Renew GitHub sign-in" }).click();
  await expect(page.locator("#signin-progress")).toHaveText("Starting sign-in…");
  await expectToolEnabled(page, false);

  // The contributor cancels it.
  await answer(page, "sign_in_github", false);
  await expect(page.locator("#signin-progress")).toHaveText("GitHub sign-in cancelled.");
  await pickTool(page, "agy");
  await expect(page.getByRole("button", { name: "Continue" })).toBeEnabled();
});

test("Continue is right for a tool saved while a sign-in ran", async ({ page }) => {
  await open(page, "/first-run", claude);
  await hold(page, "sign_in_github");
  await hold(page, "set_tool");
  await pickTool(page, "agy");
  await page.getByRole("button", { name: "Renew GitHub sign-in" }).click();
  await answer(page, "set_tool", "as scripted");
  await expect(page.getByRole("heading", { name: "agy sign-in" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Continue" })).toBeDisabled();

  await answer(page, "sign_in_github", false);
  await expect(page.locator("#signin-progress")).toHaveText("GitHub sign-in cancelled.");
  await expect(page.getByRole("button", { name: "Continue" })).toBeEnabled();
  await expect(page.locator("#continue-hint")).toContainText("All checks passed.");
});

for (const url of ["/first-run", "/choose-hive", "/preferences"])
  test(`${url} says which relay to stop before the tool can be changed`, async ({ page }) => {
    const own = { ...relay, status: "working" };
    const review = { name: "bees-review", mode: "Idle", relay: own, task: null, reason: null };
    const bees = { ...review, name: "bees" };
    const stopOther =
      "To change the AI tool, stop your other relays first, on the Your relays page.";
    const stopOwn = "To change the AI tool, stop contributing first, on the Status page.";

    // Only a relay beside the hive's own runs.
    await open(page, url, { ...claude, relays: [review] });
    await expect(page.getByText(stopOther)).toBeVisible();
    await expectToolEnabled(page, false);

    // Stop contributing, on the Status page, stops every relay.
    await push(page, { ...claude, relay: own, relays: [bees, review] });
    await expect(page.getByText(stopOwn)).toBeVisible();
    await expectToolEnabled(page, false);

    // The hive's own relay keeps its row after it has stopped.
    const stopped = { ...own, status: "stopped" };
    await push(page, { ...claude, relay: stopped, relays: [{ ...bees, relay: stopped }, review] });
    await expect(page.getByText(stopOther)).toBeVisible();
    await expectToolEnabled(page, false);

    await push(page, { ...claude, relay: stopped, relays: [{ ...bees, relay: stopped }] });
    await expectToolEnabled(page, true);
    await expect(page.getByText("To change the AI tool")).toBeHidden();
  });
