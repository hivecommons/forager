import { expect, test } from "@playwright/test";
import type { Page } from "@playwright/test";

// What is known before a start is said before it: that hivectl has another AI
// tool saved for the hive, and that Forager cannot read the usage of a model.

const model = "gemini-4-neon-high";
const state = {
  mode: "Idle",
  reason: null,
  relay: null,
  task: null,
  quota: null,
  hive: { hub_url: "wss://bees.example/contribute", hive_name: "bees" },
  quota_reserve_percent: 20,
  tool: "agy",
  relay_model: { model, effort: "high" },
  hive_model: { model, effort: "" },
  default_model: { model: "", effort: "" },
  relay_role: null,
  setup: { consent: "Ok" },
};
const claude = "claude-sonnet-5-5-high";
const onClaude = {
  relay_model: { model: claude, effort: "high" },
  hive_model: { model: claude, effort: "" },
};

const open = async (page: Page, url: string, more: object = {}, own_tools?: string[]) => {
  await page.addInitScript(
    ({ state, own_tools, models }) => {
      const answers: Record<string, unknown> = {
        get_state: state,
        default_hub: "https://hub.example",
        list_hub_hives: [],
        joined_hives: [
          {
            name: "bees",
            hub: "wss://bees.example/contribute",
            active: true,
            disabled: false,
            own_tools,
            relays: ["docs"],
            relay_tools: { docs: "agy" },
            relay_models: { docs: { model: models[1], effort: "high" } },
          },
        ],
        offered_models: { models, all_answered: true },
        check_hive_rules: {
          can_start: true,
          why: null,
          accepted_models: [],
          min_effort: null,
          any_model: true,
        },
        computer: { memory_gb: 32, free_memory_gb: 24, cpus: 8 },
      };
      Object.assign(window, {
        __TAURI__: {
          core: {
            async invoke(command: string) {
              if (command in answers) return answers[command];
              throw new Error(`The test has no answer for ${command}`);
            },
          },
          event: { listen: async () => () => {} },
        },
      });
    },
    { state: { ...state, ...more }, own_tools, models: [model, claude] },
  );
  await page.goto(url);
};
const why = (page: Page) => page.locator("#start-why");
const start = (page: Page) => page.getByRole("button", { name: "Start", exact: true });

test("another tool saved in hivectl is said before Start, with the ways on", async ({ page }) => {
  await open(page, "/choose-hive", {}, ["omp"]);
  await expect(why(page)).toHaveText(
    'hivectl has Oh My Pi saved for this hive, so the hive\'s own relay cannot run agy. To use agy, add a relay for it under "Run more than one relay". Or choose Oh My Pi here.',
  );
  await expect(start(page)).toBeDisabled();
  await expect(page.locator("#rules")).toHaveText("");
});

for (const [what, saved] of [
  ["the same tool", ["agy"]],
  ["tools of which one is the chosen one", ["litellm", "agy"]],
  ["no tool", undefined],
] as [string, string[] | undefined][])
  test(`Start works when hivectl has ${what} saved`, async ({ page }) => {
    await open(page, "/choose-hive", {}, saved);
    await expect(page.locator("#rules")).toHaveText("This hive accepts any model.");
    await expect(start(page)).toBeEnabled();
    await expect(why(page)).toHaveText("");
  });

test("tools that share a name are both named, and an unknown one is not offered", async ({
  page,
}) => {
  await open(page, "/choose-hive", {}, ["litellm", "openrouter"]);
  await expect(why(page)).toContainText("hivectl has LiteLLM or OpenRouter saved");
  await expect(why(page)).toContainText("Or choose LiteLLM or OpenRouter here.");
  await open(page, "/choose-hive", {}, ["no-such-tool"]);
  await expect(why(page)).toContainText("hivectl has no-such-tool saved");
  await expect(why(page)).not.toContainText("Or choose");
});

const unread =
  "With a Claude model, agy takes no tasks: Forager can read agy's usage only for Gemini models. Choose a Gemini model.";

for (const url of ["/choose-hive", "/relays", "/relay-settings#docs"])
  test(`${url} says that agy takes no tasks with a Claude model`, async ({ page }) => {
    await open(page, url, onClaude);
    const note = page.locator("#unread-model");
    await expect(note).toHaveText(unread);
    if (url === "/choose-hive") await expect(start(page)).toBeEnabled();
    const list = page.locator("#model");
    await list.selectOption(model);
    await expect(note).toHaveText("");
    await list.selectOption(claude);
    await expect(note).toHaveText(unread);
  });

for (const url of ["/choose-hive", "/relays"])
  test(`${url} says nothing of the kind for Claude Code`, async ({ page }) => {
    await open(page, url, { ...onClaude, tool: "claude" });
    await expect(page.locator("#model")).toHaveValue(claude);
    await expect(page.locator("#unread-model")).toHaveText("");
  });

test("a default model counts too", async ({ page }) => {
  const follows = { ...onClaude, hive_model: { model: "", effort: "" } };
  await open(page, "/choose-hive", { ...follows, default_model: { model: claude, effort: "" } });
  await expect(page.locator("#unread-model")).toHaveText(unread);
});

const starting = { relay: "docs", downloading: true, since: 1 };
for (const url of ["/simple-view", "/relays", "/choose-hive", "/activity", "/preferences", "/help"])
  test(`the foot of the sidebar names the relay that starts, on ${url}`, async ({ page }) => {
    const reason = { RelayStartFailed: { action: "Choose Start" } };
    await open(page, url, { mode: "NeedsAttention", reason, starting });
    await expect(page.locator("#sidebar-state")).toHaveText("Downloading…");
    await expect(page.locator("#sidebar-hive")).toHaveText("docs");
    await expect(page.locator("#sidebar-status")).toHaveAttribute("data-kind", "working");
    // The banner is about the hive's own relay, which still needs something.
    if (url === "/simple-view")
      await expect(page.locator("#state")).toHaveAttribute("data-kind", "attention");
  });
