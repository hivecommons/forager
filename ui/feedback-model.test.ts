import assert from "node:assert/strict";
import { test } from "node:test";
import { blank, draftOf, kindOf, similar } from "./feedback-model.ts";

const issues = [
  { number: 11, title: "Model list stays empty when the hive was down" },
  { number: 12, title: "Show how long a task has been running" },
  { number: 13, title: "The relay stops after an hour" },
  { number: 14, title: "Relays page: stopped relays stay in the list" },
];
const numbers = (title: string) => similar(title, issues).map(({ number }) => number);

test("issues that share two words with the title are offered, the most alike first", () => {
  assert.deepEqual(numbers("The model list is empty after the hive restarts"), [11]);
  assert.deepEqual(numbers("Relay stopped"), [13, 14]);
  assert.deepEqual(numbers("Tasks running for long"), [12]);
});

test("one word is enough only when the title has no other", () => {
  assert.deepEqual(numbers("Relays"), [13, 14]);
  assert.deepEqual(numbers("The colour of a relay"), []);
});

test("a title without a word of its own finds nothing", () => {
  assert.deepEqual(numbers(""), []);
  assert.deepEqual(numbers("Forager does not show the"), []);
});

test("no more than three are offered", () => {
  const many = Array.from({ length: 9 }, (_, n) => ({ number: n, title: `relay stops ${n}` }));
  assert.equal(similar("relay stops", many).length, 3);
});

test("an idea about the look is a design, and a problem never is", () => {
  const written = { ...blank(), design: true, page: "Hives" };
  assert.equal(kindOf(written), "problem");
  assert.equal(draftOf(written).page, "");
  const idea = { ...written, kind: "idea" as const };
  assert.equal(kindOf(idea), "design");
  assert.equal(draftOf(idea).page, "Hives");
});

test("diagnostics are on for a problem and off for an idea, and names are off", () => {
  const { diagnostics, names } = draftOf(blank());
  assert.deepEqual([diagnostics, names], [true, false]);
  assert.equal(draftOf({ ...blank(), kind: "idea" }).diagnostics, false);
});
