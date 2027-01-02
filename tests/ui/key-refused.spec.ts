import { expect, test } from "./scripted-service.ts";

// The Status page while the server of the AI tool refuses the API key.

const state = {
  mode: "NeedsAttention",
  reason: {
    ToolKeyRefused: {
      action: "Enter a working one in Preferences, then stop the relay and start it again",
    },
  },
  relay: { hive_name: "bees", status: "held", isolation: "podman", version: "6.0.0" },
  task: null,
  quota: null,
  hive: { hub_url: "https://bees.example", hive_name: "bees" },
  quota_reserve_percent: 20,
  tool: "openrouter",
  task_limit: 3,
  relay_model: { model: "anthropic/claude-sonnet-5.6", effort: "high" },
  relay_role: null,
  setup: { consent: "Ok" },
};

test("a refused API key is named, and its button leads to the key", async ({ page }) => {
  await page.setViewportSize({ width: 600, height: 500 });
  await page.addInitScript((state) => {
    (window as any).foragerTest = {
      core: { invoke: async (command: string) => (command === "get_state" ? state : null) },
      event: { listen: async () => () => {} },
    };
  }, state);
  await page.goto("/simple-view");
  await expect(page.locator("#state-label")).toHaveText("Needs attention");
  await expect(page.locator("#why")).toHaveText(
    "The AI server refused the API key. Enter a working one in Preferences, then stop the relay and start it again.",
  );
  await expect(page.getByRole("link", { name: "Open setup checklist" })).toHaveCount(0);
  await page.getByRole("link", { name: "Open Preferences" }).click();
  await expect(page).toHaveURL(/\/preferences(\.html)?#openrouter$/);
  await expect(page.getByLabel("API key", { exact: true })).toBeFocused();
});
