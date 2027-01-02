import { expect, test, type Page } from "./scripted-service.ts";

type Asked = { hive: string; model: string; effort: string };

// Opens the choose-hive page on a scripted service. Alpha lists model names,
// Beta lists patterns and Gamma has no model list. Asked with no model, the
// service answers as forager-core does: nothing can start, and the answer
// carries what the hive accepts. A typed model is accepted, with no list, as
// a hive answers for a model it takes. `chosen` is the hive the service
// already has when the page opens.
async function open(page: Page, chosen: string | null): Promise<void> {
  await page.addInitScript((chosen) => {
    const hub = "https://hub.example";
    const hives = ["Alpha", "Beta", "Gamma"];
    const joined: string[] = chosen === null ? [] : [chosen];
    const state = {
      mode: "Idle",
      reason: null,
      relay: null,
      setup: { consent: "Ok" },
      hive: chosen === null ? null : { hub_url: hub, hive_name: chosen },
    };
    const answer = {
      can_start: false,
      why: "Choose a model and effort to check them against the hive's rules.",
      accepted_models: [] as string[],
      accepted_models_are_patterns: false,
      any_model: false,
      min_effort: null,
    };
    const noModel: Record<string, object> = {
      Alpha: { ...answer, accepted_models: ["claude-opus-5-5", "claude-sonnet-5-5"] },
      Beta: {
        ...answer,
        accepted_models: ["claude-opus-5", "claude-sonnet-5", "claude-fable-5", "gpt-6-sol"],
        accepted_models_are_patterns: true,
      },
      Gamma: { ...answer, any_model: true },
    };
    // Every rules question the page asked, in order.
    const asked: { hive: string; model: string; effort: string }[] = [];
    Object.assign(window, {
      asked,
      foragerTest: {
        core: {
          async invoke(command: string, args: { hive: string; model: string; effort: string }) {
            switch (command) {
              case "get_state":
                return state;
              case "default_hub":
                return hub;
              case "list_hub_hives":
                return hives.map((name) => ({
                  name,
                  description: null,
                  open_work: 3,
                  hub_url: hub,
                  joined: false,
                }));
              case "joined_hives":
                return joined.map((name) => ({ name, hub, active: true, disabled: false }));
              case "join_hive":
                joined.push(args.hive);
                return { ...state, hive: { hub_url: hub, hive_name: args.hive } };
              case "offered_models":
                throw "no answer";
              case "check_hive_rules":
                asked.push({ hive: args.hive, model: args.model, effort: args.effort });
                if (args.model === "") return noModel[args.hive];
                return { ...answer, can_start: true, why: null };
              default:
                throw new Error(`Unexpected Forager command: ${command}`);
            }
          },
        },
        event: { listen: async () => () => {} },
      },
    });
  }, chosen);
  await page.goto("/choose-hive.html");
}

const asked = (page: Page) => page.evaluate(() => (window as unknown as { asked: Asked[] }).asked);

// The models the Model list offers, without its first entry, "Choose a model",
// and its last, "Another model…".
const listedModels = (page: Page) =>
  page
    .getByLabel("Model", { exact: true })
    .locator("option")
    .evaluateAll((options) =>
      options.slice(1, -1).map((option) => (option as HTMLOptionElement).value),
    );

const chooseFirst = "Choose a model and effort to check them against the hive's rules.";
const betaAccepts =
  "This hive accepts: models matching claude-opus-5, claude-sonnet-5, claude-fable-5, gpt-6-sol.";
const alphaAccepts = "This hive accepts: claude-opus-5-5, claude-sonnet-5-5.";

test("a newly chosen hive shows what it accepts before a model is typed", async ({ page }) => {
  await open(page, null);
  const model = page.getByLabel("Model", { exact: true });
  const modelName = page.getByLabel("Model name");
  const rules = page.locator("#rules");
  const why = page.locator("#start-why");
  const start = page.getByRole("button", { name: "Start", exact: true });

  await page.getByRole("button", { name: "Join Beta" }).click();
  await expect(rules).toHaveText(betaAccepts);
  expect(await listedModels(page)).toEqual([]);
  await expect(model).toHaveValue("");
  await expect(why).toHaveText(chooseFirst);
  await expect(start).toBeDisabled();

  await page.getByRole("button", { name: "Join Gamma" }).click();
  await expect(rules).toHaveText("This hive accepts any model.");
  expect(await listedModels(page)).toEqual([]);
  await expect(model).toHaveValue("");
  await expect(why).toHaveText(chooseFirst);
  await expect(start).toBeDisabled();

  await page.getByRole("button", { name: "Join Alpha" }).click();
  await expect(rules).toHaveText(alphaAccepts);
  expect(await listedModels(page)).toEqual(["claude-opus-5-5", "claude-sonnet-5-5"]);
  await expect(model).toHaveValue("");
  await expect(why).toHaveText(chooseFirst);
  await expect(start).toBeDisabled();

  expect(await asked(page)).toEqual([
    { hive: "Beta", model: "", effort: "high" },
    { hive: "Gamma", model: "", effort: "high" },
    { hive: "Alpha", model: "", effort: "high" },
  ]);

  // While a model is being typed, what the hive accepts stays in view.
  await model.selectOption("Another model…");
  await modelName.pressSequentially("cl");
  await expect(modelName).toHaveValue("cl");
  await expect(rules).toHaveText(alphaAccepts);
  expect(await listedModels(page)).toEqual(["claude-opus-5-5", "claude-sonnet-5-5"]);
  await expect(why).toHaveText(chooseFirst);
  await expect(start).toBeDisabled();

  // A typed model that passes the check is what lets Start run, as before.
  await modelName.fill("claude-opus-5-5");
  await modelName.blur();
  await expect(start).toBeEnabled();
  await expect(why).toHaveText("");
});

test("a hive chosen earlier shows what it accepts when the page opens", async ({ page }) => {
  await open(page, "Beta");

  await expect(page.locator("#rules")).toHaveText(betaAccepts);
  await expect(page.getByLabel("Model", { exact: true })).toHaveValue("");
  await expect(page.locator("#start-why")).toHaveText(chooseFirst);
  await expect(page.getByRole("button", { name: "Start", exact: true })).toBeDisabled();
  expect(await asked(page)).toEqual([{ hive: "Beta", model: "", effort: "high" }]);
});
