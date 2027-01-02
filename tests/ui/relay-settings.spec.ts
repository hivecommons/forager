import { expect, test } from "./scripted-service.ts";
import type { Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

// The settings of one relay, ui/relay-settings.html, and the ways to it: its
// page under Status and its row on Your relays.

const relay = { hive_name: "bees", status: "working", isolation: "podman", version: "6.0.0" };
const noWork = { NoWork: { action: "Wait for work to become available" } };
const row = (name: string) => ({
  name,
  mode: "Idle",
  relay,
  task: null,
  reason: noWork,
  quota: null,
});
const state = {
  mode: "Idle",
  reason: noWork,
  hive: { hub_url: "https://hub.example", hive_name: "bees" },
  relay,
  task: null,
  quota: null,
  tool: "claude",
  setup: { consent: "Ok" },
  after_task: null,
  starting: null,
  relays: [row("bees"), row("docs")],
  relay_role: null as string | null,
  relay_roles: { docs: "reviewer" } as Record<string, string>,
  relay_model: { model: "claude-opus-5-5", effort: "high" },
  hive_model: { model: "", effort: "" },
  default_model: { model: "claude-opus-5-5", effort: "high" },
  default_limits: {},
  hive_limits: {},
  relay_limits: { docs: { memory_gb: 7 } },
  started_limits: { bees: {}, docs: { memory_gb: 7 } },
};
const alone = { ...state, relays: [row("bees")] };

type Scripted = { calls: [string, unknown][]; push(state: unknown): void };

// `refusal` is what the service answers a save with, instead of the new state.
// With `away` it does not answer the first question for the state.
const open = async (
  page: Page,
  url: string,
  { first = state as object, tools = {}, refusal = null as string | null, away = false } = {},
) => {
  await page.addInitScript(
    ({ first, tools, refusal, away }) => {
      // Kept while a Save leads to another page.
      const calls: [string, unknown][] = JSON.parse(sessionStorage.getItem("calls") ?? "[]");
      const handlers = new Map<string, ((event: { payload: unknown }) => void)[]>();
      const models: Record<string, object> = {
        docs: { model: "claude-sonnet-5-5", effort: "low" },
      };
      Object.assign(window, {
        calls,
        push(payload: unknown) {
          for (const handler of handlers.get("forager://state") ?? []) handler({ payload });
        },
        foragerTest: {
          core: {
            async invoke(command: string, args?: { name: string; model: string; effort: string }) {
              switch (command) {
                case "get_state":
                  if (away) {
                    away = false;
                    throw "Not running";
                  }
                  return first;
                case "joined_hives":
                  return [
                    {
                      name: "bees",
                      active: true,
                      relays: ["docs", "scan"],
                      relay_tools: { docs: "claude", scan: "claude", ...tools },
                      relay_models: models,
                    },
                  ];
                case "computer":
                  return { memory_gb: 32, free_memory_gb: 24, cpus: 8 };
                case "offered_models":
                  return {
                    models: ["claude-opus-5-5", "claude-sonnet-5-5"],
                    all_answered: true,
                  };
                case "check_hive_rules":
                  return {
                    can_start: true,
                    why: null,
                    accepted_models: [],
                    accepted_models_are_patterns: false,
                    min_effort: "medium",
                    any_model: true,
                  };
                case "edit_relay":
                  calls.push([command, args]);
                  sessionStorage.setItem("calls", JSON.stringify(calls));
                  if (refusal !== null) throw refusal;
                  models[args!.name] = { model: args!.model, effort: args!.effort };
                  return first;
              }
              throw `The test has no answer for ${command}`;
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
    { first, tools, refusal, away },
  );
  await page.goto(url);
};
const calls = (page: Page) => page.evaluate(() => (window as unknown as Scripted).calls);
const title = (page: Page) => page.getByRole("heading", { level: 1 });
const box = (page: Page, name: string) => page.getByLabel(name, { exact: true });

test("the page of a relay shows its limits and leads to its settings", async ({ page }) => {
  await open(page, "/simple-view#relay=docs");
  await expect(page.locator("#limits-card")).toHaveText(/Limits\s*7 GB memory\s*2 CPUs/);
  const card = page.locator("#tool-card");
  await expect(card).toBeVisible();
  await expect(card).toHaveText(/AI tool\s*Claude Code\s*.*claude-sonnet-5-5 · effort low/);
  await page.getByRole("link", { name: "Settings", exact: true }).click();
  await expect(title(page)).toHaveText("Settings for docs");
  await expect(box(page, "Model")).toHaveValue("claude-sonnet-5-5");
  await expect(box(page, "Effort")).toHaveValue("low");
  await expect(box(page, "Role")).toHaveValue("reviewer");
  await page.getByText("Advanced: memory and CPU").click();
  await expect(box(page, "Memory limit")).toHaveValue("7");
  await expect(page.locator("#cpus option:checked")).toHaveText("Default (2)");
  await expect(page.locator("#applies")).toHaveText(
    /^Copies change when you save: .* apply the next time each copy starts\.$/,
  );
  await expect(page.locator('.nav-relays [aria-current="page"]')).toHaveText("docs");
  await page.getByRole("link", { name: "Back to docs" }).click();
  await expect(title(page)).toHaveText("docs");
});

test("one Save keeps all of it, for that relay", async ({ page }) => {
  await open(page, "/relay-settings#docs");
  await box(page, "Model").selectOption("claude-opus-5-5");
  await box(page, "Effort").selectOption("max");
  await box(page, "Role").fill(" Scanner ");
  await page.getByText("Advanced: memory and CPU").click();
  await box(page, "Memory limit").selectOption("12");
  await page.getByRole("button", { name: "Save" }).click();
  await expect(page.locator("#saved")).toHaveText(
    "Saved for docs. What runs now keeps its model, role and limits until it is stopped and started again.",
  );
  expect(await calls(page)).toEqual([
    [
      "edit_relay",
      {
        name: "docs",
        role: "scanner",
        model: "claude-opus-5-5",
        effort: "max",
        limits: { memory_gb: 12 },
        copies: 1,
      },
    ],
  ]);
});

test("the hive's own relay can follow the defaults", async ({ page }) => {
  await open(page, "/simple-view", { first: { ...alone, hive_model: state.relay_model } });
  await expect(title(page)).toHaveText("Status");
  // The hive has relays saved beside its own, so its own relay is a card, and
  // its card leads to the settings.
  await page.getByRole("link", { name: "Settings: bees", exact: true }).click();
  await expect(title(page)).toHaveText("Settings for bees");
  await expect(page.getByRole("link", { name: "Back to Status" })).toBeVisible();
  await expect(box(page, "Effort")).toBeEnabled();
  await box(page, "Model").selectOption({ label: "Default (claude-opus-5-5)" });
  // The effort stays its own until the default is picked for it too.
  await expect(box(page, "Effort")).toBeEnabled();
  await expect(box(page, "Effort")).toHaveValue("high");
  await box(page, "Effort").selectOption({ label: "Default (high)" });
  await page.getByRole("button", { name: "Save" }).click();
  await expect(page.locator("#saved")).toContainText("Saved for bees.");
  expect(await calls(page)).toEqual([
    ["edit_relay", { name: "bees", role: null, model: "", effort: "", limits: {}, copies: 1 }],
  ]);
});

const helium = { model: "gemini-helium-high", effort: "" };
for (const [what, more, shown, saved] of [
  ["an effort of its own", { hive_model: { model: "", effort: "max" } }, "max", ["", "max"]],
  [
    "a model of its own",
    { hive_model: { model: "claude-sonnet-5-5", effort: "" } },
    "Default (high)",
    ["claude-sonnet-5-5", ""],
  ],
  ["nothing of its own", {}, "Default (high)", ["", ""]],
  // The name of an agy model says its effort.
  ["the default model of agy", { tool: "agy", default_model: helium }, "high", ["", ""]],
] as [string, object, string, string[]][])
  test(`the hive's own relay with ${what} keeps it over a Save`, async ({ page }) => {
    await open(page, "/relay-settings#bees", { first: { ...alone, ...more } });
    await expect(title(page)).toHaveText("Settings for bees");
    await expect(page.locator("#effort option:checked")).toHaveText(shown);
    await expect(box(page, "Effort")).toBeEnabled({ enabled: what !== "the default model of agy" });
    await box(page, "Role").fill("scanner");
    await page.getByRole("button", { name: "Save" }).click();
    await expect(page.locator("#saved")).toContainText("Saved for bees.");
    const [[, args]] = (await calls(page)) as [string, { model: string; effort: string }][];
    expect([args.model, args.effort]).toEqual(saved);
  });

test("the form comes when the service answers again", async ({ page }) => {
  await open(page, "/relay-settings#docs", { away: true });
  await expect(page.locator("#none")).toContainText("Forager could not read the settings");
  await page.evaluate((next) => (window as unknown as Scripted).push(next), state);
  await expect(title(page)).toHaveText("Settings for docs");
  await expect(box(page, "Model")).toHaveValue("claude-sonnet-5-5");
  await expect(page.locator("#none")).toBeHidden();
});

test("another model can be typed, and a refusal is said while the form stays", async ({ page }) => {
  await open(page, "/relay-settings#docs", { refusal: "this hivectl cannot change the model" });
  await box(page, "Model").selectOption({ label: "Another model…" });
  await expect(box(page, "Model name")).toBeFocused();
  await box(page, "Model name").fill("claude-next");
  await box(page, "Model name").press("Enter");
  await expect(page.getByRole("alert")).toHaveText(
    "Could not save the settings: this hivectl cannot change the model",
  );
  await expect(box(page, "Model name")).toHaveValue("claude-next");
});

test("a tool that keeps its own effort has no list for it", async ({ page }) => {
  await open(page, "/relay-settings#docs", { tools: { docs: "openrouter" } });
  await expect(page.locator("#model")).toBeVisible();
  await expect(page.locator("#effort")).toBeHidden();
});

test("a relay that does not run is reached from Your relays, and leads back there", async ({
  page,
}) => {
  await open(page, "/relays");
  await page.getByRole("link", { name: "Settings: scan" }).click();
  await expect(title(page)).toHaveText("Settings for scan");
  await expect(page.locator("#model option:checked")).toHaveText("As saved in hivectl");
  await expect(page.locator("#applies")).toHaveText("Used when this relay starts.");
  await page.getByRole("link", { name: "Back to Your relays" }).click();
  await expect(title(page)).toHaveText("Your relays");
});

test("Save leads back to where the page was opened from, which says it once", async ({ page }) => {
  await open(page, "/relays");
  await page.getByRole("link", { name: "Settings: scan" }).click();
  await box(page, "Role").fill("scanner");
  await page.getByRole("button", { name: "Save" }).click();
  await expect(title(page)).toHaveText("Your relays");
  await expect(page.locator("#status")).toHaveText("Saved for scan. Used when it starts.");
  await expect(page.getByRole("button", { name: "Start: scan" })).toBeVisible();
  expect((await calls(page)).length).toBe(1);
  await page.reload();
  await expect(title(page)).toHaveText("Your relays");
  await expect(page.getByRole("button", { name: "Start: scan" })).toBeVisible();
  await expect(page.locator("#status")).toHaveText("");
});

test("what was saved for a running relay is said on its own page, until another is shown", async ({
  page,
}) => {
  await open(page, "/relay-settings#docs");
  await page.getByRole("button", { name: "Save" }).click();
  await expect(title(page)).toHaveText("docs");
  await expect(page.locator("#saved")).toContainText("Saved for docs.");
  await page.locator(".nav-relays").getByRole("link", { name: "bees" }).click();
  await expect(title(page)).toHaveText("bees");
  await expect(page.locator("#saved")).toHaveText("");
});

test("news of the relay leaves what is typed, and an unknown name is said", async ({ page }) => {
  await open(page, "/relay-settings#docs");
  await box(page, "Role").fill("ci");
  await page.evaluate((next) => (window as unknown as Scripted).push(next), {
    ...state,
    relays: [row("bees")],
  });
  await expect(page.locator("#applies")).toHaveText("Used when this relay starts.");
  await expect(box(page, "Role")).toHaveValue("ci");
  await page.goto("/relay-settings#other");
  await expect(page.locator("#none")).toHaveText("bees has no relay with this name.");
  await expect(page.locator("#form")).toBeHidden();
});

const three = {
  ...state,
  relays: [row("bees"), row("docs"), row("bees.2"), { ...row("docs.2"), role: "reviewer" }],
  relay_copies: { bees: 2, docs: 3 },
  copies_short: { docs: "docs 3 did not start: it may use 7 GB of memory." },
};

test("the copies stand behind their relay, and lead to its settings", async ({ page }) => {
  await open(page, "/simple-view", { first: three });
  await expect(page.locator(".nav-relays a")).toHaveText([
    "All relays",
    "bees",
    "bees 2",
    "docs",
    "docs 2",
  ]);
  await expect(page.getByRole("button", { name: "Stop: docs 2" })).toBeVisible();
  await expect(page.locator('li[data-relay="docs"]')).toContainText("docs 3 did not start");
  await page.locator(".nav-relays").getByRole("link", { name: "docs 2" }).click();
  await expect(title(page)).toHaveText("docs 2");
  await expect(page.locator("#tool-card")).toContainText("claude-sonnet-5-5 · effort low");
  await expect(page.locator("#copies-short")).toBeHidden();
  await page.getByRole("link", { name: "Settings", exact: true }).click();
  await expect(title(page)).toHaveText("Settings for docs");
  await expect(box(page, "Copies")).toHaveValue("3");
  await page.getByRole("link", { name: "Back to docs" }).click();
  await expect(page.locator("#copies-short")).toContainText("docs 3 did not start");
});

test("Copies adds up the memory, says when it does not fit, and is saved", async ({ page }) => {
  await open(page, "/relay-settings#docs");
  const sum = page.locator("#copies-sum");
  await expect(sum).toBeHidden();
  await box(page, "Copies").fill("3");
  await page.getByText("Advanced: memory and CPU").click();
  await expect(sum).toHaveText("3 copies × 7 GB = 21 GB. This computer has room for 24 GB more.");
  await box(page, "Memory limit").selectOption("12");
  await expect(sum).toHaveText(/^3 copies × 12 GB = 36 GB\. .* more\.$/);
  // A number that does not fit unfolds the limits, so that this is seen.
  await page.getByText("Advanced: memory and CPU").click();
  await box(page, "Copies").fill("9");
  await expect(sum).toBeVisible();
  await expect(sum).toHaveText(/ Only 3 would run\.$/);
  await box(page, "Copies").fill("40");
  await page.getByRole("button", { name: "Save" }).click();
  expect(await calls(page)).toEqual([]);
  await box(page, "Copies").fill("2");
  await page.getByRole("button", { name: "Save" }).click();
  await expect(page.locator("#saved")).toContainText("Saved for docs.");
  expect((await calls(page)).map(([, args]) => (args as { copies: number }).copies)).toEqual([2]);
});

test("the sum counts the copies that run now, also when some end meanwhile", async ({ page }) => {
  await open(page, "/relay-settings#docs", { first: three });
  await box(page, "Copies").fill("9");
  const sum = page.locator("#copies-sum");
  await expect(sum).toHaveText(/ Only 5 would run\.$/);
  await page.evaluate((next) => (window as unknown as Scripted).push(next), state);
  await expect(sum).toHaveText(/ Only 4 would run\.$/);
  await expect(box(page, "Copies")).toHaveValue("9");
});

type ScriptedApp = {
  foragerTest: { core: { invoke(command: string, args?: unknown): Promise<unknown> } };
};

test("the free memory is read again when copies started or ended", async ({ page }) => {
  await open(page, "/relay-settings#docs");
  await box(page, "Copies").fill("3");
  const sum = page.locator("#copies-sum");
  await expect(sum).toContainText("24 GB");
  await page.evaluate((next) => {
    const { core } = (window as unknown as ScriptedApp).foragerTest;
    const answer = core.invoke;
    core.invoke = async (command, args) =>
      command === "computer"
        ? { memory_gb: 32, free_memory_gb: 11, cpus: 8 }
        : answer(command, args);
    (window as unknown as Scripted).push(next);
  }, three);
  await expect(sum).toContainText("11 GB");
});

test("what is typed while a Save is on its way stays", async ({ page }) => {
  await open(page, "/relay-settings#docs");
  await page.evaluate(() => {
    const { core } = (window as unknown as ScriptedApp).foragerTest;
    const answer = core.invoke;
    core.invoke = async (command, args) => {
      if (command === "edit_relay")
        await new Promise((go) => Object.assign(window, { answerSave: go }));
      return answer(command, args);
    };
  });
  await page.getByRole("button", { name: "Save" }).click();
  await box(page, "Role").fill("ci");
  await page.evaluate(() => (window as unknown as { answerSave(): void }).answerSave());
  await expect(page.locator("#status")).toContainText("Saved");
  await expect(box(page, "Role")).toHaveValue("ci");
});

test("Your relays has a running copy with its relay's settings", async ({ page }) => {
  await open(page, "/relays", { first: three });
  await expect(page.locator(".relay-card-name").filter({ hasText: "docs 2" })).toHaveCount(1);
  const settings = page.getByRole("link", { name: "Settings: docs 2" });
  await expect(settings).toHaveAttribute("href", "relay-settings.html#docs");
  // A press names it as the row does, and the service gets hivectl's name.
  await page.getByRole("button", { name: "Pause: docs 2" }).click();
  // An error of one relay is on its card.
  await expect(page.locator(".relay-card-error")).toContainText("Could not pause docs 2");
  await page.getByRole("button", { name: "Open session: docs 2" }).click();
  await expect(page.locator("#error")).toContainText("Could not open the session of docs 2");
});

test("a screen reader hears of a copy by the name the page shows", async ({ page }) => {
  await open(page, "/simple-view", { first: three });
  await expect(page.locator('li[data-relay="docs.2"]')).toBeVisible();
  const paused = three.relays.map((each) =>
    each.name === "docs.2" ? { ...each, mode: "Paused", reason: "Paused" } : each,
  );
  await page.evaluate((next) => (window as unknown as Scripted).push(next), {
    ...three,
    relays: paused,
  });
  await expect(page.locator("#announce")).toHaveText(/^docs 2: Paused/);
});

for (const colorScheme of ["light", "dark"] as const) {
  test(`the settings fit the smallest window and are accessible, ${colorScheme}`, async ({
    page,
  }) => {
    await page.emulateMedia({ colorScheme });
    await open(page, "/relay-settings#docs");
    await page.getByText("Advanced: memory and CPU").click();
    await box(page, "Model").selectOption({ label: "Another model…" });
    for (const [width, height] of [
      [800, 600],
      [600, 500],
    ]) {
      await page.setViewportSize({ width, height });
      const main = page.locator("main");
      expect(await main.evaluate((el) => el.scrollWidth - el.clientWidth)).toBe(0);
      expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
    }
  });
}
