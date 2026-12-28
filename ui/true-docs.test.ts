import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

// What the documents say about things that are tested elsewhere, or that are
// plain from the code. A document is read as one line, so a sentence is found
// wherever its lines break.
const doc = (name: string) =>
  readFileSync(new URL(`../docs/${name}.md`, import.meta.url), "utf8").replace(/\s+/g, " ");

test("the documents say that the relays you added are taken back after a crash", () => {
  const guide = doc("using-forager");
  assert.doesNotMatch(guide, /does not adopt the extra named relays/);
  assert.match(
    guide,
    /so it does with the relays you added \(see below\) if Forager had started them/,
  );
  const architecture = doc("architecture");
  assert.doesNotMatch(architecture, /never look(s|ed) for/);
  assert.match(architecture, /supervises those again too \(`adopt_named_relays`, below\)/);
});

test("the guide says what a mistake in the settings file costs", () => {
  const guide = doc("using-forager");
  // 256 or more is no reserve that is held at 100: the whole file is refused.
  assert.doesNotMatch(guide, /anything larger is held at 100/);
  assert.match(guide, /every other setting is gone too: your agreement,/);
  assert.match(guide, /keep a copy of the file before you edit it/);
  assert.match(guide, /When there is no file yet, this is the smallest one that loads:/);
});

test("the tester guide sends you to Troubleshooting with the sentence the window shows", () => {
  const guide = doc("testing");
  assert.doesNotMatch(guide, /Forager shows a code/);
  assert.match(
    guide,
    /\*\*Forager needs attention\*\*: the Status page says why\. Search for that sentence/,
  );
});

test("the architecture page has a row for every command the window can send", () => {
  const read = (path: string) => readFileSync(new URL(`../${path}`, import.meta.url), "utf8");
  const commands = read("crates/forager-core/src/protocol.rs").match(
    /^pub enum Command \{\n([\s\S]*?)^\}/m,
  )?.[1];
  assert.ok(commands, "no `pub enum Command` in protocol.rs");
  // Only a variant starts with a capital letter at this depth.
  const variants = [...commands.matchAll(/^ {4}([A-Z]\w*)/gm)].map((found) => found[1]);
  assert.ok(variants.includes("Hello") && variants.includes("StartSignIn"), variants.join(", "));

  const table = read("docs/architecture.md")
    .split("### Commands (window → service)\n")[1]
    ?.match(/^\|.*(?:\n\|.*)*/m)?.[0];
  assert.ok(table, "no table of commands in architecture.md");
  // A row can name more than one command: "`Pause` / `Resume`".
  const named = table
    .split("\n")
    .flatMap((row) => [...row.split("|")[1].matchAll(/`(\w+)`/g)].map((found) => found[1]));
  assert.deepEqual(
    variants.filter((variant) => !named.includes(variant)),
    [],
    "commands without a row in docs/architecture.md",
  );
});
