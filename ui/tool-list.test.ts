import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { TOOLS, toolInfo } from "./ai-tool.ts";

// The service's own list of tools: the name of each entry, the command that
// signs in to it, whether it uses the GitHub sign-in, whether its relays stop
// after a number of tasks, and whether it chooses its model itself.
const source = readFileSync(
  new URL("../crates/forager-core/src/tools.rs", import.meta.url),
  "utf8",
);
const constant = (name: string) => source.match(new RegExp(`const ${name}: &str = "(.*?)"`))?.[1];
const entries = source
  .slice(source.indexOf("pub const TOOLS"), source.indexOf("/// The tool called"))
  .split("    Tool {")
  .slice(1)
  .map((entry) => {
    const [, text, name] = entry.match(/name: (?:"(.*?)"|(\w+)),/) ?? [];
    return {
      name: text ?? constant(name),
      signIn: entry.match(/command: "(.*?)"/)?.[1] ?? null,
      withGitHub: entry.includes("SignIn::GitHub"),
      countsTasks: entry.includes("Usage::NotReadable"),
      choosesModel: entry.includes("chooses_model: true"),
      access: entry.includes("SignIn::Preferences")
        ? {
            key: {
              name: entry.match(/name: "([A-Z_]+)"/)?.[1],
              required: entry.includes("required: true"),
            },
            address: entry.includes("Address::Asked"),
          }
        : null,
      models: [...(entry.split("models: &[")[1] ?? "").matchAll(/"(.*?)"/g)].map((m) => m[1]),
    };
  });

test("the window and the service have the same AI tools, in the same order", () => {
  assert.deepEqual(
    TOOLS.map(({ name, signIn, withGitHub, countsTasks, choosesModel, access }) => ({
      name,
      signIn,
      withGitHub: !!withGitHub,
      countsTasks: !!countsTasks,
      choosesModel: !!choosesModel,
      access: access ?? null,
    })),
    entries.map(({ models, ...entry }) => entry),
  );
});

test("each model the service offers is one the Model list takes for its tool", () => {
  for (const { name, models, access, choosesModel } of entries) {
    // The models of the contributor's own server are not known here.
    assert.equal(models.length > 0, !access?.address && !choosesModel, `the models of ${name}`);
    for (const model of models) assert.match(model, toolInfo(name ?? "").modelName);
  }
});

test("Claude Code is first, and the other tools are in the order of their labels", () => {
  const labels = TOOLS.slice(1).map((tool) => tool.label);
  assert.equal(TOOLS[0].name, "claude");
  assert.deepEqual(
    labels,
    [...labels].sort((a, b) => a.localeCompare(b, "en")),
  );
});

// How each tool is spelled in the testers' guide's "What you need" list. A
// tool added to the code needs a spelling here and a sentence there, or the
// test below fails.
const spellings: Record<string, string> = {
  claude: "Claude Code",
  agy: "agy",
  bob: "Bob",
  cline: "Cline",
  codex: "Codex",
  copilot: "GitHub Copilot",
  goose: "Goose",
  litellm: "LiteLLM",
  "llm-d": "llm-d",
  omp: "Oh My Pi",
  openhands: "OpenHands",
  openrouter: "OpenRouter",
  pi: "Pi",
  vllm: "vLLM",
};

test("the testers' guide lists every AI tool a tester can lend, and no other", () => {
  const guide = readFileSync(new URL("../docs/testing.md", import.meta.url), "utf8").replace(
    /\s+/g,
    " ",
  );
  const list = guide.slice(guide.indexOf("An AI tool:"), guide.indexOf("About 5 GB"));
  assert.ok(list, "docs/testing.md has no 'An AI tool' entry");
  const named = [...list.matchAll(/\*\*(.+?)\*\*/g)].map((match) => match[1]);
  const expected = TOOLS.map(({ name }) => {
    const spelling = spellings[name];
    assert.ok(spelling, `docs/testing.md has no spelling for the tool ${name}`);
    return spelling;
  });
  assert.deepEqual([...named].sort(), [...expected].sort());
});
