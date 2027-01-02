import { expect, test } from "./scripted-service.ts";
import type { Page } from "@playwright/test";

// The model and effort on the AI tool card of the Status page: what the
// running relay was started with, and what was chosen since then.

type Choice = { model: string; effort: string };

const opusHigh: Choice = { model: "claude-opus-5-5", effort: "high" };

// Opens the Status page on a scripted service: `started` is what the relay was
// started with (null when it was given none), `saved` is the choice saved for
// the next start.
async function open(
  page: Page,
  relay: { status: string; started: Choice | null },
  saved: Choice,
): Promise<void> {
  await page.addInitScript(
    ({ relay, saved }) => {
      const state = {
        mode: "Idle",
        reason: { NoWork: { action: "Wait for work to become available" } },
        hive: { hub_url: "https://hub.example", hive_name: "example-hive" },
        relay: {
          hive_name: "example-hive",
          status: relay.status,
          isolation: "podman",
          version: "6.0.0",
          ...(relay.started ? { model: relay.started } : {}),
        },
        relay_model: saved,
        task: null,
        quota: null,
      };
      Object.assign(window, {
        foragerTest: {
          core: {
            async invoke(command: string) {
              if (command === "get_state") return state;
              throw new Error(`The test has no answer for ${command}`);
            },
          },
          event: { listen: async () => () => {} },
        },
      });
    },
    { relay, saved },
  );
  await page.goto("/simple-view");
  await expect(page.locator("#state-label")).toHaveText("Idle");
}

const card = (page: Page) => page.locator("#tool-card");

test("the AI tool card says what the running relay was started with, not what was chosen since", async ({
  page,
}) => {
  await open(page, { status: "ready", started: opusHigh }, { ...opusHigh, effort: "max" });
  await expect(card(page)).toContainText(
    "Started with claude-opus-5-5 · effort high (effort max from the next start)",
  );
  await expect(card(page)).not.toContainText("Chosen");
});

test("the AI tool card names another model chosen for the next start, and fits the window", async ({
  page,
}) => {
  await page.setViewportSize({ width: 600, height: 500 });
  await open(
    page,
    { status: "working", started: opusHigh },
    { model: "claude-sonnet-5-5", effort: "low" },
  );
  await expect(card(page)).toContainText(
    "Started with claude-opus-5-5 · effort high (claude-sonnet-5-5 · effort low from the next start)",
  );
  const wide = await page.evaluate(() => {
    const el = document.querySelector("#tool-card")!;
    return el.scrollWidth > el.clientWidth || document.body.scrollWidth > window.innerWidth;
  });
  expect(wide).toBe(false);
});

test("the AI tool card names no next start when the running relay has the saved choice", async ({
  page,
}) => {
  await open(page, { status: "ready", started: opusHigh }, opusHigh);
  await expect(card(page)).toContainText(/Started with claude-opus-5-5 · effort high\s*$/);
});

test("the AI tool card says what is chosen when no relay runs, or none was given", async ({
  page,
}) => {
  await open(page, { status: "stopped", started: opusHigh }, { ...opusHigh, effort: "max" });
  await expect(card(page)).toContainText(/Chosen: claude-opus-5-5 · effort max\s*$/);
});
