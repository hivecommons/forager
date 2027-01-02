import { expect, test, type Page } from "./scripted-service.ts";
import { typeModel } from "./type-model";

type Saved = { model: string; effort: string };

// What the scripted service has when the page opens: the hive it has chosen
// (null for none), and the model and effort saved for each hive's relay.
interface Service {
  chosen: string | null;
  saved: Record<string, Saved>;
}

// Opens the choose-hive page on a scripted service with two hives, Alpha and
// Beta. As the real service does, its state carries `relay_model` only when a
// choice is saved for the chosen hive. Both hives accept every model.
// `set_relay_model` refuses a model with "$" in it, in the words and with the
// code the service uses. `start_contributing` is refused, so the page stays
// open for the test to read.
async function open(page: Page, service: Service): Promise<void> {
  await page.addInitScript((service) => {
    const hub = "https://hub.example";
    const saved = service.saved;
    let chosen = service.chosen;
    // The saves and starts the page asked for, in order.
    const calls: string[] = [];
    // Every rules question the page asked, in order.
    const asked: string[] = [];
    const handlers: ((event: { payload: unknown }) => void)[] = [];
    const state = () => ({
      mode: "Idle",
      reason: null,
      relay: null,
      setup: { consent: "Ok" },
      hive: chosen === null ? null : { hub_url: hub, hive_name: chosen },
      ...(chosen !== null && saved[chosen] ? { relay_model: saved[chosen] } : {}),
    });
    Object.assign(window, {
      calls,
      asked,
      // The service sends its state to the window, as it does after every
      // change. Given a choice, it first saves that for the chosen hive, as
      // if it had been saved from somewhere else.
      sendState(choice?: { model: string; effort: string }) {
        if (choice && chosen !== null) saved[chosen] = choice;
        for (const handler of handlers) handler({ payload: state() });
      },
      foragerTest: {
        core: {
          async invoke(command: string, args: { hive: string; model: string; effort: string }) {
            switch (command) {
              case "get_state":
                return state();
              case "default_hub":
                return hub;
              case "list_hub_hives":
                return ["Alpha", "Beta"].map((name) => ({
                  name,
                  description: null,
                  open_work: 3,
                  hub_url: hub,
                  joined: false,
                }));
              case "joined_hives":
                return chosen === null
                  ? []
                  : [{ name: chosen, hub, active: true, disabled: false }];
              case "join_hive":
                chosen = args.hive;
                return state();
              case "offered_models":
                throw "no answer";
              case "check_hive_rules":
                asked.push(`${args.hive} [${args.model}] [${args.effort}]`);
                if (args.model === "")
                  return {
                    can_start: false,
                    why: "Choose a model and effort to check them against the hive's rules.",
                    accepted_models: [],
                    any_model: true,
                    min_effort: null,
                  };
                return { can_start: true, why: null, accepted_models: [], min_effort: null };
              case "set_relay_model":
                calls.push(`save ${args.hive} [${args.model}] [${args.effort}]`);
                if (args.model.includes("$"))
                  throw "the model for this relay start contains '$', which a relay's environment cannot carry (INVALID_MODEL)";
                saved[args.hive] = { model: args.model, effort: args.effort };
                return state();
              case "start_contributing":
                calls.push("start");
                throw "refused by the test";
              default:
                throw new Error(`Unexpected Forager command: ${command}`);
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
  // The page has finished loading: it listens for the service's state.
  await expect(page.getByRole("status")).toHaveText("2 hives on this hub.");
}

const calls = (page: Page) => page.evaluate(() => (window as unknown as { calls: string[] }).calls);
const asked = (page: Page) => page.evaluate(() => (window as unknown as { asked: string[] }).asked);
const sendState = (page: Page, choice?: Saved) =>
  page.evaluate(
    (choice) => (window as unknown as { sendState: (choice?: Saved) => void }).sendState(choice),
    choice,
  );

const startButton = (page: Page) => page.getByRole("button", { name: "Start", exact: true });
const refusedStart = "Could not start: refused by the test";

test("Start saves the checked model and effort for the hive, then starts", async ({ page }) => {
  await open(page, { chosen: "Alpha", saved: {} });
  const model = page.getByLabel("Model", { exact: true });
  const effort = page.getByLabel("Effort");
  // With nothing saved the page opens as it did before choices were saved.
  await expect(model).toHaveValue("");
  await expect(effort).toHaveValue("high");
  await expect(startButton(page)).toBeDisabled();

  await typeModel(page, "claude-opus-5-5");
  await effort.selectOption("max");
  await startButton(page).click();

  await expect(page.getByRole("status")).toHaveText(refusedStart);
  expect(await calls(page)).toEqual(["save Alpha [claude-opus-5-5] [max]", "start"]);
});

test("a save the service refuses sends no start and says why once, without its code", async ({
  page,
}) => {
  await open(page, { chosen: "Alpha", saved: {} });
  await typeModel(page, "claude$opus");
  await startButton(page).click();

  const why =
    "the model for this relay start contains '$', which a relay's environment cannot carry";
  await expect(page.getByRole("status")).toHaveText(`Could not save the model and effort: ${why}`);
  const shown = await page.locator("main").innerText();
  expect(shown.split(why)).toHaveLength(2);
  await expect(page.locator("main")).not.toContainText(/\([A-Z_]+\)/);
  expect(await calls(page)).toEqual(["save Alpha [claude$opus] [high]"]);
  await expect(startButton(page)).toBeEnabled();
});

test("a model changed after its check is not saved until it is checked again", async ({ page }) => {
  await open(page, { chosen: "Alpha", saved: {} });
  await typeModel(page, "claude-opus-5-5");
  await expect(startButton(page)).toBeEnabled();

  // Typing another model makes the answer stale: Start waits for a new one.
  const modelName = page.getByLabel("Model name");
  await modelName.selectText();
  await modelName.pressSequentially("claude-sonnet-5-5");
  await expect(modelName).toHaveValue("claude-sonnet-5-5");
  await expect(startButton(page)).toBeDisabled();
  expect(await calls(page)).toEqual([]);

  await modelName.blur();
  await startButton(page).click();
  await expect(page.getByRole("status")).toHaveText(refusedStart);
  expect(await calls(page)).toEqual(["save Alpha [claude-sonnet-5-5] [high]", "start"]);
});

test("the model is saved as it was checked, without the spaces typed around it", async ({
  page,
}) => {
  await open(page, { chosen: "Alpha", saved: {} });
  await typeModel(page, "  claude-opus-5-5 ");
  await startButton(page).click();

  await expect(page.getByRole("status")).toHaveText(refusedStart);
  expect(await asked(page)).toEqual(["Alpha [] [high]", "Alpha [claude-opus-5-5] [high]"]);
  expect(await calls(page)).toEqual(["save Alpha [claude-opus-5-5] [high]", "start"]);
});

test("a page opened with a saved choice shows it and lets Start run", async ({ page }) => {
  await open(page, {
    chosen: "Alpha",
    saved: { Alpha: { model: "claude-sonnet-5-5", effort: "medium" } },
  });

  await expect(page.getByLabel("Model", { exact: true })).toHaveValue("claude-sonnet-5-5");
  await expect(page.getByLabel("Effort")).toHaveValue("medium");
  await expect(startButton(page)).toBeEnabled();
  expect(await asked(page)).toEqual(["Alpha [claude-sonnet-5-5] [medium]"]);
});

test("choosing a hive that has a saved choice shows that choice", async ({ page }) => {
  await open(page, {
    chosen: null,
    saved: { Beta: { model: "claude-opus-5-5", effort: "xhigh" } },
  });
  await page.getByRole("button", { name: "Join Beta" }).click();

  await expect(page.getByLabel("Model", { exact: true })).toHaveValue("claude-opus-5-5");
  await expect(page.getByLabel("Effort")).toHaveValue("xhigh");
  await expect(startButton(page)).toBeEnabled();
  expect(await asked(page)).toEqual(["Beta [claude-opus-5-5] [xhigh]"]);
});

test("a saved choice the service sends after the page opened is shown and checked", async ({
  page,
}) => {
  await open(page, { chosen: "Alpha", saved: {} });
  await sendState(page, { model: "claude-sonnet-5-5", effort: "low" });

  await expect(page.getByLabel("Model", { exact: true })).toHaveValue("claude-sonnet-5-5");
  await expect(page.getByLabel("Effort")).toHaveValue("low");
  await expect(startButton(page)).toBeEnabled();
  expect(await asked(page)).toEqual(["Alpha [] [high]", "Alpha [claude-sonnet-5-5] [low]"]);
});

test("a saved choice does not replace a model the contributor typed", async ({ page }) => {
  await open(page, {
    chosen: "Alpha",
    saved: { Alpha: { model: "claude-sonnet-5-5", effort: "medium" } },
  });
  const model = page.getByLabel("Model", { exact: true });
  await expect(model).toHaveValue("claude-sonnet-5-5");

  await typeModel(page, "claude-opus-5-5");
  await sendState(page);

  await expect(page.getByLabel("Model name")).toHaveValue("claude-opus-5-5");
  await startButton(page).click();
  await expect(page.getByRole("status")).toHaveText(refusedStart);
  expect(await calls(page)).toEqual(["save Alpha [claude-opus-5-5] [medium]", "start"]);
});

test("a saved choice does not replace an effort the contributor picked", async ({ page }) => {
  await open(page, {
    chosen: "Alpha",
    saved: { Alpha: { model: "claude-sonnet-5-5", effort: "medium" } },
  });
  const effort = page.getByLabel("Effort");
  await expect(effort).toHaveValue("medium");

  await effort.selectOption("max");
  await sendState(page);

  await expect(effort).toHaveValue("max");
  await startButton(page).click();
  await expect(page.getByRole("status")).toHaveText(refusedStart);
  expect(await calls(page)).toEqual(["save Alpha [claude-sonnet-5-5] [max]", "start"]);
});
