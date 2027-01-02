import { expect, test } from "./scripted-service.ts";
import type { Page } from "@playwright/test";

type Choice = { model: string; effort: string };

const opusHigh: Choice = { model: "claude-opus-5-5", effort: "high" };
const opusMax: Choice = { model: "claude-opus-5-5", effort: "max" };

// What the page says about a relay that was started with `opusHigh`.
const kept =
  "The relay running now keeps its model and effort (claude-opus-5-5, high) until it is stopped and started again. Start saves your choice for that next start.";

interface Service {
  // The choice saved for the hive's relay.
  saved: Choice;
  // The hive's relay: its status and what it was started with, or null when
  // there is none. A relay that was given no model has no `model`.
  relay: { status: string; model?: Choice } | null;
}

// Opens the choose-hive page on a scripted service with one hive, Alpha,
// chosen. The hive accepts every model. Start is refused, so the page stays
// open for the test to read.
async function open(page: Page, service: Service): Promise<void> {
  await page.addInitScript((service) => {
    const hub = "https://hub.example";
    let { saved, relay } = service;
    // The saves and starts the page asked for, in order.
    const calls: string[] = [];
    const handlers: ((event: { payload: unknown }) => void)[] = [];
    const state = () => ({
      mode: "Idle",
      reason: null,
      relay: relay && { isolation: "podman", ...relay },
      relay_model: saved,
      setup: { consent: "Ok" },
      hive: { hub_url: hub, hive_name: "Alpha" },
    });
    Object.assign(window, {
      calls,
      // The relay changes, and the service sends its state to the window.
      sendRelay(next: typeof relay) {
        relay = next;
        for (const handler of handlers) handler({ payload: state() });
      },
      foragerTest: {
        core: {
          async invoke(command: string, args: { model: string; effort: string }) {
            switch (command) {
              case "get_state":
                return state();
              case "default_hub":
                return hub;
              case "list_hub_hives":
                return [
                  { name: "Alpha", description: null, open_work: 3, hub_url: hub, joined: true },
                ];
              case "joined_hives":
                return [{ name: "Alpha", hub, active: true, disabled: false }];
              case "check_hive_rules":
                return { can_start: true, why: null, accepted_models: [], min_effort: null };
              case "set_relay_model":
                calls.push(`save [${args.model}] [${args.effort}]`);
                saved = { model: args.model, effort: args.effort };
                return state();
              case "start_contributing":
                calls.push("start");
                throw "refused by the test";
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
  }, service);
  await page.goto("/choose-hive.html");
  // The page has finished loading, and the hive has accepted the choice.
  await expect(page.getByRole("status")).toHaveText("1 hive on this hub.");
  await expect(page.getByRole("button", { name: "Start", exact: true })).toBeEnabled();
}
const calls = (page: Page) => page.evaluate(() => (window as unknown as { calls: string[] }).calls);
const sendRelay = (page: Page, relay: Service["relay"]) =>
  page.evaluate(
    (relay) =>
      (window as unknown as { sendRelay: (relay: Service["relay"]) => void }).sendRelay(relay),
    relay,
  );
const line = (page: Page) => page.locator("#model-status");

test("an effort picked while a relay runs says, before Start, that the relay keeps its own", async ({
  page,
}) => {
  await open(page, { saved: opusHigh, relay: { status: "ready", model: opusHigh } });
  await page.getByLabel("Effort").selectOption("max");
  await expect(line(page)).toHaveText(kept);

  // Start is still there: it saves the choice.
  await page.getByRole("button", { name: "Start", exact: true }).click();
  await expect(page.getByRole("status")).toContainText("refused by the test");
  expect(await calls(page)).toEqual(["save [claude-opus-5-5] [max]", "start"]);

  // The choice the relay was started with needs no line.
  await page.getByLabel("Effort").selectOption("high");
  await expect(page.getByRole("button", { name: "Start", exact: true })).toBeEnabled();
  await expect(line(page)).toHaveText("");
});

test("a page opened with a saved choice the running relay does not use says so", async ({
  page,
}) => {
  await open(page, { saved: opusMax, relay: { status: "working", model: opusHigh } });
  await expect(line(page)).toHaveText(kept);

  // A relay that was given no model: what it runs with is not known.
  await sendRelay(page, { status: "working" });
  await expect(line(page)).toHaveText(
    "The relay running now keeps its model and effort until it is stopped and started again. Start saves your choice for that next start.",
  );
});

test("a choice made while no relay runs says nothing about a running relay", async ({ page }) => {
  await open(page, { saved: opusMax, relay: { status: "ready", model: opusHigh } });
  await expect(line(page)).toHaveText(kept);

  await sendRelay(page, { status: "stopped", model: opusHigh });
  await expect(line(page)).toHaveText("");
  await sendRelay(page, null);
  await expect(line(page)).toHaveText("");
});
