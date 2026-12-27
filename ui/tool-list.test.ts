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
