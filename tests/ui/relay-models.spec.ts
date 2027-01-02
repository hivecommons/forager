import { expect, test, type Page } from "./scripted-service.ts";
import { typeModel } from "./type-model";

type Offer = { models: string[]; all_answered: boolean };

const threeModels = ["claude-opus-5-5", "claude-sonnet-5-5", "claude-fable-5-2"];

// Opens "Your relays" on a scripted service that works for the hive "beta".
// Beta lists patterns, most of them for other tools, and alpha lists names.
// The answers about the models Forager offers are given by the test, with
// `answerOffer`, and `choose` makes another hive the chosen one. Each hive's own
// relay has a model and effort saved, and Beta refuses "claude-haiku-5-5".
async function open(page: Page): Promise<void> {
  await page.addInitScript(() => {
    let chosen = "beta";
    const accepts: Record<string, object> = {
      alpha: { accepted_models: ["Claude Opus 5", "claude-opus-7"] },
      beta: {
        accepted_models: ["claude-opus-5", "gpt-6-sol", "glm-5.4:*"],
        accepted_models_are_patterns: true,
      },
    };
    const saved: Record<string, object> = {
      alpha: { model: "claude-opus-7", effort: "max" },
      beta: { model: "my-own-model", effort: "medium" },
    };
    const added: object[] = [];
    const waiting: { hive: string; answer: (offer: object | null) => void }[] = [];
    let tell = (_event: { payload: object }) => {};
    const state = () => ({
      mode: "Idle",
      reason: null,
      relay: null,
      hive: { hub_url: "https://hub.example", hive_name: chosen },
      relay_model: saved[chosen],
      relays: [],
      relay_roles: {},
    });
    Object.assign(window, {
      added,
      isAsked: (hive: string) => waiting.some((question) => question.hive === hive),
      // Answers the oldest open question about `hive`; null fails it.
      answerOffer(hive: string, offer: object | null) {
        const index = waiting.findIndex((question) => question.hive === hive);
        waiting.splice(index, 1)[0].answer(offer);
      },
      choose(hive: string) {
        chosen = hive;
        tell({ payload: state() });
      },
      foragerTest: {
        core: {
          async invoke(command: string, args: Record<string, string> = {}) {
            switch (command) {
              case "get_state":
                return state();
              case "joined_hives":
                return ["alpha", "beta"].map((name) => ({
                  name,
                  hub: "",
                  active: name === chosen,
                  disabled: false,
                }));
              case "offered_models":
                return new Promise((resolve, reject) =>
                  waiting.push({
                    hive: args.hive,
                    answer: (offer) => (offer ? resolve(offer) : reject("no answer")),
                  }),
                );
              case "check_hive_rules":
                return {
                  can_start: args.model !== "" && args.model !== "claude-haiku-5-5",
                  why: `${args.model} is not accepted by this hive`,
                  min_effort: "low",
                  ...accepts[args.hive],
                };
              case "add_relay":
                added.push(args);
                return state();
              default:
                throw new Error(`Unexpected Forager command: ${command}`);
            }
          },
        },
        event: {
          listen: async (name: string, handler: typeof tell) => {
            if (name === "forager://state") tell = handler;
            return () => {};
          },
        },
      },
    });
  });
  await page.goto("/relays.html");
}

interface Scripted {
  added: { model: string }[];
  isAsked(hive: string): boolean;
  answerOffer(hive: string, offer: Offer | null): void;
  choose(hive: string): void;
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

const model = (page: Page) => page.getByLabel("Model", { exact: true });
const modelName = (page: Page) => page.getByLabel("Model name");
const entries = (page: Page) => model(page).locator("option");
const note = (page: Page) => page.locator("#model-note");
const rules = (page: Page) => page.locator("#rules");
const listOf = (...models: string[]) => ["Choose a model", ...models, "Another model…"];
const added = async (page: Page) =>
  (await page.evaluate(() => (window as unknown as Scripted).added)).map((relay) => relay.model);

test("a hive that lists patterns fills the Model list with the models it accepts", async ({
  page,
}) => {
  await open(page);
  // The model saved for the hive's own relay is the one to begin with, and it
  // is in the list before and after the hive answers.
  await expect(entries(page)).toHaveText(listOf("my-own-model"));
  await expect(note(page)).toHaveText("Asking the hive which Claude models it accepts…");
  await answerOffer(page, "beta", { models: threeModels, all_answered: true });

  await expect(entries(page)).toHaveText(listOf(...threeModels, "my-own-model"));
  await expect(model(page)).toHaveValue("my-own-model");
  await expect(page.getByLabel("Effort")).toHaveValue("medium");
  await expect(modelName(page)).toBeHidden();
  await expect(note(page)).toHaveText("");
  // The patterns are not shown beside the list; the minimum effort is.
  await expect(rules(page)).toHaveText("Minimum effort: low.");

  await page.getByLabel("Name", { exact: true }).fill("beta-review");
  await model(page).selectOption("claude-sonnet-5-5");
  await page.getByRole("button", { name: "Add relay" }).click();
  await expect(page.getByRole("status")).toContainText("Added beta-review.");
  expect(await added(page)).toEqual(["claude-sonnet-5-5"]);
});

test("Another model lets a model be typed, and the hive's rules decide", async ({ page }) => {
  await open(page);
  await answerOffer(page, "beta", { models: threeModels, all_answered: true });
  await page.getByLabel("Name", { exact: true }).fill("beta-review");
  const add = page.getByRole("button", { name: "Add relay" });

  // Nothing typed yet: the form asks for a name and adds nothing.
  await model(page).selectOption("Another model…");
  await expect(modelName(page)).toBeVisible();
  await add.click();
  await expect(modelName(page)).toBeFocused();
  expect(await added(page)).toEqual([]);

  await typeModel(page, "claude-haiku-5-5");
  await add.click();
  await expect(page.getByRole("alert")).toHaveText(
    "Could not add beta-review: claude-haiku-5-5 is not accepted by this hive",
  );
  await typeModel(page, " claude-opus-5 ");
  await add.click();
  await expect(page.getByRole("status")).toContainText("Added beta-review.");
  expect(await added(page)).toEqual(["claude-opus-5"]);

  // Back on the list the box is gone, and the form can be sent without it.
  await model(page).selectOption("claude-fable-5-2");
  await expect(modelName(page)).toBeHidden();
  await page.getByLabel("Name", { exact: true }).fill("beta-docs");
  await add.click();
  await expect.poll(() => added(page)).toEqual(["claude-opus-5", "claude-fable-5-2"]);
});

test("a hive that does not answer about the models says so", async ({ page }) => {
  await open(page);
  await answerOffer(page, "beta", null);

  await expect(note(page)).toContainText("The hive did not answer for every Claude model");
  // What the hive did say is shown in full.
  await expect(rules(page)).toHaveText(
    "This hive accepts: models matching claude-opus-5, gpt-6-sol, glm-5.4:*. Minimum effort: low.",
  );
  await expect(entries(page)).toHaveText(listOf("my-own-model"));
  await expect(model(page)).toHaveValue("my-own-model");
});

test("a hive that accepts none of the models says so", async ({ page }) => {
  await open(page);
  await answerOffer(page, "beta", { models: [], all_answered: true });

  await expect(note(page)).toContainText("accepts none of the Claude models Forager offers");
  await expect(rules(page)).toContainText("models matching claude-opus-5, gpt-6-sol, glm-5.4:*.");
});

test("a late answer for a hive that is no longer chosen is dropped", async ({ page }) => {
  await open(page);
  await expect(page.getByRole("heading", { name: "beta", exact: true })).toBeVisible();
  await page.evaluate(() => (window as unknown as Scripted).choose("alpha"));
  await expect(page.getByRole("heading", { name: "alpha", exact: true })).toBeVisible();

  await answerOffer(page, "beta", { models: threeModels, all_answered: true });
  await expect(note(page)).toHaveText("Asking the hive which Claude models it accepts…");
  await expect(entries(page)).toHaveText(listOf("claude-opus-7"));

  // Alpha lists names: one Claude Code takes, and one that is only to read.
  await answerOffer(page, "alpha", { models: ["claude-opus-5-5"], all_answered: true });
  await expect(entries(page)).toHaveText(listOf("claude-opus-5-5", "claude-opus-7"));
  await expect(rules(page)).toContainText("This hive accepts: Claude Opus 5, claude-opus-7.");
});

test("after a change of hive the form begins with the new hive's saved model", async ({ page }) => {
  await open(page);
  await expect(model(page)).toHaveValue("my-own-model");
  await page.evaluate(() => (window as unknown as Scripted).choose("alpha"));
  await expect(page.getByRole("heading", { name: "alpha", exact: true })).toBeVisible();

  await expect(model(page)).toHaveValue("claude-opus-7");
  await expect(page.getByLabel("Effort")).toHaveValue("max");
});
