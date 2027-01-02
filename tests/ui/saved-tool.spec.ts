import { expect, test } from "./scripted-service.ts";
import type { Page } from "@playwright/test";
import { expectTool } from "./ai-tool-field";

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

// `docs` is the AI tool of the one relay added to the hive, "docs".
const open = async (
  page: Page,
  url: string,
  more: object = {},
  own_tools?: string[],
  docs = "agy",
  canEdit = false,
) => {
  await page.addInitScript(
    ({ state, own_tools, models, docs, canEdit }) => {
      const changes: object[] = [];
      const answers: Record<string, unknown> = {
        get_state: state,
        can_set_saved_hive_tool: canEdit,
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
            relay_tools: { docs },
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
        savedToolChanges: changes,
        foragerTest: {
          core: {
            async invoke(command: string, args: { hive: string; tool: string | null }) {
              if (command === "set_saved_hive_tool") {
                changes.push(args);
                const row = (answers.joined_hives as { own_tools?: string[] }[])[0];
                row.own_tools = args.tool === null ? [] : [args.tool];
                const next = {
                  ...state,
                  tool: args.tool ?? "claude",
                  hive_tool: args.tool ?? undefined,
                  hive_model: { model: "", effort: "" },
                  relay_model: null,
                };
                answers.get_state = next;
                return next;
              }
              if (command in answers) return answers[command];
              throw new Error(`The test has no answer for ${command}`);
            },
          },
          event: { listen: async () => () => {} },
        },
      });
    },
    { state: { ...state, ...more }, own_tools, canEdit, models: [model, claude], docs },
  );
  await page.goto(url);
};
const why = (page: Page) => page.locator("#start-why");
const start = (page: Page) => page.getByRole("button", { name: "Start", exact: true });

const onward = (page: Page) => page.locator("#btn-add-relay");
const filledNote = (page: Page) => page.locator("#filled-note");
const nameBox = (page: Page) => page.locator("#name");

test("another tool saved in hivectl is said before Start, with the ways on", async ({ page }) => {
  await open(page, "/choose-hive", {}, ["omp"], "claude");
  await expect(why(page)).toHaveText(
    "This hive is saved in hivectl with Oh My Pi, so its own relay cannot run agy. Add a relay for agy, or choose Oh My Pi above.",
  );
  await expect(start(page)).toBeDisabled();
  await expect(page.locator("#rules")).toHaveText("");
  await expect(onward(page)).toHaveText("Add an agy relay");
  await expect(page.getByRole("button", { name: /^Remove / })).toHaveCount(0);
});

test("a supported hivectl changes the saved tool after one confirmation", async ({ page }) => {
  await open(page, "/choose-hive", {}, ["omp"], "claude", true);
  await expect(page.getByRole("radio", { name: /Oh My Pi.*Saved for this hive/ })).toBeVisible();
  // The buttons are the ways on, as in the approved picture 4 of #889.
  await expect(why(page)).toHaveText(
    "Oh My Pi is saved for this hive, so its relay cannot run agy yet.",
  );
  await expect(page.getByRole("button", { name: "Remove Oh My Pi", exact: true })).toBeVisible();
  const change = page.getByRole("button", { name: "Use Antigravity instead" });
  await expect(onward(page)).toBeVisible();
  const dialog = page.getByRole("dialog", { name: "Use Antigravity for bees?" });
  await change.click();
  await dialog.getByRole("button", { name: "Cancel" }).click();
  expect(await page.evaluate(() => Reflect.get(window, "savedToolChanges"))).toEqual([]);
  await change.click();
  await dialog.getByRole("button", { name: "Use instead" }).click();
  await expect(page.getByRole("radio", { name: /Antigravity.*Saved for this hive/ })).toBeVisible();
  expect(await page.evaluate(() => Reflect.get(window, "savedToolChanges"))).toEqual([
    { hive: "bees", tool: "agy" },
  ]);
  await expect(page.locator("#model")).toHaveValue("");
});

test("the saved tool can be removed while it is selected", async ({ page }) => {
  await open(page, "/choose-hive", {}, ["agy"], "claude", true);
  await expect(page.getByRole("radio", { name: /Antigravity.*Saved for this hive/ })).toBeVisible();
  await page.getByRole("button", { name: "Remove Antigravity", exact: true }).click();
  await page
    .getByRole("dialog", { name: "Remove Antigravity from bees?" })
    .getByRole("button", { name: "Remove", exact: true })
    .click();
  await expect(page.getByText("bees now follows your default AI tool.")).toBeVisible();
  expect(await page.evaluate(() => Reflect.get(window, "savedToolChanges"))).toEqual([
    { hive: "bees", tool: null },
  ]);
});

test("the hive's running relay locks the saved tool controls", async ({ page }) => {
  await open(page, "/choose-hive", { relay: { status: "running" } }, ["agy"], "claude", true);
  await expect(
    page.getByRole("button", { name: "Remove Antigravity", exact: true }),
  ).toBeDisabled();
  await expect(page.locator("#saved-hive-tool-note")).toContainText("Stop the hive's own relay");
});

test("the button fills in Add a relay, once", async ({ page }) => {
  await open(page, "/choose-hive", { relay_role: "review" }, ["omp"], "claude");
  await onward(page).click();
  await expect(filledNote(page)).toHaveText(
    "Filled in from your choices on the Hives page. Choose Add relay, then Start in the list above.",
  );
  await expect(nameBox(page)).toHaveValue("bees-agy");
  await expect(nameBox(page)).toBeFocused();
  await expect(nameBox(page)).toHaveAccessibleDescription(/Filled in from your choices/);
  await expectTool(page, "agy");
  await expect(page.locator("#model")).toHaveValue(model);
  await expect(page.locator("#role")).toHaveValue("review");

  await page.goto("/relays");
  await expect(page.locator("#rules")).toHaveText("This hive accepts any model.");
  await expect(filledNote(page)).toBeHidden();
  await expect(nameBox(page)).toHaveValue("");
});

test("a typed model and its effort are filled in too", async ({ page }) => {
  await open(page, "/choose-hive", { ...onClaude, tool: "claude" }, ["omp"]);
  await expect(onward(page)).toHaveText("Add a Claude Code relay");
  await page.locator("#model").selectOption({ label: "Another model…" });
  await page.locator("#model-name").fill("claude-next");
  await page.locator("#effort").selectOption("low");
  await onward(page).click();
  await expect(nameBox(page)).toHaveValue("bees-claude");
  await expectTool(page, "claude");
  await expect(page.locator("#model-name")).toHaveValue("claude-next");
  await expect(page.locator("#effort")).toHaveValue("low");
});

const relay = { name: "docs", mode: "Idle", relay: null, task: null, reason: null, quota: null };
for (const [what, relays, says] of [
  ["a relay", [], "Your relay docs can: start it on Your relays."],
  ["a running relay", [relay], "Your relay docs can, and it is running."],
] as [string, object[], string][])
  test(`with ${what} for the tool, the button only goes to Your relays`, async ({ page }) => {
    await open(page, "/choose-hive", { relays }, ["omp"]);
    await expect(why(page)).toContainText(`${says} Or choose Oh My Pi above.`);
    await expect(onward(page)).toHaveText("Go to Your relays");
    await onward(page).click();
    await expect(page.locator("#rules")).toHaveText("This hive accepts any model.");
    await expect(filledNote(page)).toBeHidden();
    await expect(nameBox(page)).toHaveValue("");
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
    await expect(onward(page)).toBeHidden();
  });

test("tools that share a name are both named, and an unknown one is not offered", async ({
  page,
}) => {
  await open(page, "/choose-hive", {}, ["litellm", "openrouter"], "claude");
  await expect(why(page)).toContainText("in hivectl with LiteLLM or OpenRouter,");
  await expect(why(page)).toContainText("or choose LiteLLM or OpenRouter above.");
  await open(page, "/choose-hive", {}, ["no-such-tool"], "claude");
  await expect(why(page)).toContainText("in hivectl with no-such-tool,");
  await expect(why(page)).not.toContainText("or choose");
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
