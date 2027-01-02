import { expect, test, type Page } from "./scripted-service.ts";

type Offer = { models: string[]; all_answered: boolean };
type Saved = { model: string; effort: string };

// The model in the hive's answers that it refuses.
const refusedModel = "claude-haiku-5-5";
const threeModels = ["claude-opus-5-5", "claude-sonnet-5-5", "claude-fable-5-2"];

// Opens the choose-hive page on a scripted service with two hives. Beta lists
// patterns, most of them for other tools, and Alpha lists names. Both refuse
// `refusedModel` and take every other one. The answers about the models
// Forager offers are given by the test, with `answerOffer`. `start_contributing`
// is refused, so the page stays open for the test to read.
async function open(page: Page, chosen: string | null, saved: Saved | null = null) {
  await page.addInitScript(
    ({ chosen, saved, refusedModel }) => {
      const hub = "https://hub.example";
      const accepts: Record<string, object> = {
        Alpha: { accepted_models: ["Claude Opus 5", "claude-opus-7"] },
        Beta: {
          accepted_models: ["claude-opus-5", "gpt-6-sol", "glm-5.4:*"],
          accepted_models_are_patterns: true,
        },
      };
      // The hives asked about Forager's models, and the saves and starts.
      const offersAsked: string[] = [];
      const calls: string[] = [];
      const waiting: { hive: string; answer: (offer: object | null) => void }[] = [];
      const state = () => ({
        mode: "Idle",
        reason: null,
        relay: null,
        setup: { consent: "Ok" },
        hive: chosen === null ? null : { hub_url: hub, hive_name: chosen },
        ...(saved ? { relay_model: saved } : {}),
      });
      Object.assign(window, {
        offersAsked,
        calls,
        isAsked: (hive: string) => waiting.some((question) => question.hive === hive),
        // Answers the oldest open question about `hive`; null fails it.
        answerOffer(hive: string, offer: object | null) {
          const index = waiting.findIndex((question) => question.hive === hive);
          waiting.splice(index, 1)[0].answer(offer);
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
                  return [];
                case "join_hive":
                  chosen = args.hive;
                  return state();
                case "offered_models":
                  offersAsked.push(args.hive);
                  return new Promise((resolve, reject) =>
                    waiting.push({
                      hive: args.hive,
                      answer: (offer) => (offer ? resolve(offer) : reject("no answer")),
                    }),
                  );
                case "check_hive_rules": {
                  const refusal = { can_start: false, min_effort: "low", ...accepts[args.hive] };
                  if (args.model === "") return { ...refusal, why: "Choose a model first." };
                  if (args.model === refusedModel)
                    return { ...refusal, why: `${args.model} is not accepted by this hive` };
                  return { can_start: true, why: null, accepted_models: [], min_effort: null };
                }
                case "set_relay_model":
                  calls.push(`save ${args.hive} [${args.model}] [${args.effort}]`);
                  return state();
                case "start_contributing":
                  calls.push("start");
                  throw "refused by the test";
                default:
                  throw new Error(`Unexpected Forager command: ${command}`);
              }
            },
          },
          event: { listen: async () => () => {} },
        },
      });
    },
    { chosen, saved, refusedModel },
  );
  await page.goto("/choose-hive.html");
  // The page has finished loading: it has listed the hives.
  await expect(page.getByRole("status")).toHaveText("2 hives on this hub.");
}

interface Scripted {
  offersAsked: string[];
  calls: string[];
  isAsked(hive: string): boolean;
  answerOffer(hive: string, offer: Offer | null): void;
}
const answerOffer = async (page: Page, hive: string, offer: Offer | null) => {
  await expect
    .poll(() => page.evaluate((hive) => (window as unknown as Scripted).isAsked(hive), hive), {
      message: `the page asks ${hive} which of Forager's models it accepts`,
    })
    .toBe(true);
  await page.evaluate(
    ({ hive, offer }) => (window as unknown as Scripted).answerOffer(hive, offer),
    { hive, offer },
  );
};
const calls = (page: Page) => page.evaluate(() => (window as unknown as Scripted).calls);

const model = (page: Page) => page.getByLabel("Model", { exact: true });
const modelName = (page: Page) => page.getByLabel("Model name");
const entries = (page: Page) => model(page).locator("option");
const startButton = (page: Page) => page.getByRole("button", { name: "Start", exact: true });
const note = (page: Page) => page.locator("#model-note");
const rules = (page: Page) => page.locator("#rules");
const listOf = (...models: string[]) => ["Choose a model", ...models, "Another model…"];

test("a hive that lists patterns fills the Model list with the models it accepts", async ({
  page,
}) => {
  await open(page, "Beta");
  await expect(entries(page)).toHaveText(listOf());
  await expect(note(page)).toHaveText("Asking the hive which Claude models it accepts…");
  await answerOffer(page, "Beta", { models: threeModels, all_answered: true });

  await expect(entries(page)).toHaveText(listOf(...threeModels));
  await expect(note(page)).toHaveText("");
  // The patterns are not shown beside the list; the minimum effort is.
  await expect(rules(page)).toHaveText("Minimum effort: low.");
  // Nothing is picked for the contributor.
  await expect(model(page)).toHaveValue("");
  await expect(modelName(page)).toBeHidden();
  await expect(startButton(page)).toBeDisabled();

  await model(page).selectOption("claude-sonnet-5-5");
  await startButton(page).click();
  await expect(page.getByRole("status")).toHaveText("Could not start: refused by the test");
  expect(await calls(page)).toEqual(["save Beta [claude-sonnet-5-5] [high]", "start"]);
});

test("Another model lets a model be typed, and the hive's rules decide", async ({ page }) => {
  await open(page, "Beta");
  await answerOffer(page, "Beta", { models: threeModels, all_answered: true });
  await model(page).selectOption("Another model…");
  await expect(modelName(page)).toBeVisible();
  await expect(startButton(page)).toBeDisabled();

  await modelName(page).fill(refusedModel);
  await modelName(page).blur();
  await expect(page.locator("#start-why")).toHaveText(
    `${refusedModel} is not accepted by this hive`,
  );
  await expect(startButton(page)).toBeDisabled();

  await modelName(page).fill("claude-opus-5");
  await modelName(page).blur();
  await startButton(page).click();
  await expect(page.getByRole("status")).toHaveText("Could not start: refused by the test");
  expect(await calls(page)).toEqual(["save Beta [claude-opus-5] [high]", "start"]);

  // Back on the list, the box is gone and the picked model counts.
  await model(page).selectOption("claude-fable-5-2");
  await expect(modelName(page)).toBeHidden();
  await startButton(page).click();
  await expect.poll(() => calls(page)).toContain("save Beta [claude-fable-5-2] [high]");
});

test("a saved model that is not in the list is shown and stays in it", async ({ page }) => {
  await open(page, "Beta", { model: "my-own-model", effort: "medium" });
  await expect(model(page)).toHaveValue("my-own-model");
  await answerOffer(page, "Beta", { models: threeModels, all_answered: true });

  await expect(entries(page)).toHaveText(listOf(...threeModels, "my-own-model"));
  await expect(model(page)).toHaveValue("my-own-model");
  await expect(startButton(page)).toBeEnabled();

  await model(page).selectOption("claude-opus-5-5");
  await expect(startButton(page)).toBeEnabled();
  await expect(entries(page)).toHaveText(listOf(...threeModels, "my-own-model"));
});

test("a hive that accepts none of the models says so and shows all it accepts", async ({
  page,
}) => {
  await open(page, "Beta");
  await answerOffer(page, "Beta", { models: [], all_answered: true });

  await expect(note(page)).toContainText("accepts none of the Claude models Forager offers");
  await expect(rules(page)).toHaveText(
    "This hive accepts: models matching claude-opus-5, gpt-6-sol, glm-5.4:*. Minimum effort: low.",
  );
  await expect(entries(page)).toHaveText(listOf());
});

test("a hive that does not answer leaves the list usable and a model can be typed", async ({
  page,
}) => {
  await open(page, "Beta");
  await answerOffer(page, "Beta", null);
  await expect(note(page)).toContainText("The hive did not answer for every Claude model");
  await model(page).selectOption("Another model…");
  await modelName(page).fill("claude-opus-5-5");
  await modelName(page).blur();
  await expect(startButton(page)).toBeEnabled();

  // An answer about some of the models lists those, with the same note.
  await page.getByRole("button", { name: "Join Alpha" }).click();
  await answerOffer(page, "Alpha", { models: ["claude-fable-5-2"], all_answered: false });
  await expect(entries(page)).toHaveText(listOf("claude-fable-5-2"));
  await expect(note(page)).toContainText("The hive did not answer for every Claude model");
  await expect(modelName(page)).toHaveValue("claude-opus-5-5");
  await expect(startButton(page)).toBeEnabled();
});

test("an answer for a hive that is no longer chosen is dropped", async ({ page }) => {
  await open(page, "Beta");
  await page.getByRole("button", { name: "Join Alpha" }).click();
  await expect(page.getByRole("status")).toHaveText("Joined Alpha.");
  // Alpha lists names: one Claude Code takes, and one that is only to read.
  await expect(entries(page)).toHaveText(listOf("claude-opus-7"));

  // Beta answers late, while Alpha has not answered yet.
  await answerOffer(page, "Beta", { models: threeModels, all_answered: true });
  await expect(note(page)).toHaveText("Asking the hive which Claude models it accepts…");
  await expect(entries(page)).toHaveText(listOf("claude-opus-7"));

  await answerOffer(page, "Alpha", { models: ["claude-opus-5-5"], all_answered: true });
  await expect(entries(page)).toHaveText(listOf("claude-opus-5-5", "claude-opus-7"));
  await expect(rules(page)).toContainText("This hive accepts: Claude Opus 5, claude-opus-7.");
  expect(await page.evaluate(() => (window as unknown as Scripted).offersAsked)).toEqual([
    "Beta",
    "Alpha",
  ]);
});
