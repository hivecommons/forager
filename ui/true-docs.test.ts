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
  // Only a variant starts with a capital letter at this depth. Each one runs
  // to the start of the next, so its fields are read from that stretch.
  const found = [...commands.matchAll(/^ {4}([A-Z]\w*)/gm)];
  const variants = found.map((match) => match[1]);
  assert.ok(variants.includes("Hello") && variants.includes("StartSignIn"), variants.join(", "));
  // A field without `#[serde(default)]` above it cannot be left out, so a
  // window that reads only the table cannot form the command without it.
  const fields = new Map(
    found.map((match, index) => {
      const segment = commands.slice(match.index, found[index + 1]?.index);
      const names: string[] = [];
      let optional = false;
      for (const line of segment.split("\n")) {
        if (/^ {8}#\[serde\(default/.test(line)) {
          optional = true;
          continue;
        }
        // A field sits behind the variant's name on one line
        // (`Hello { version: u32, token: String }`) or on a line of its own.
        for (const field of line.matchAll(/(?:^ {8}|(?<=[{,] ))(\w+):/g)) {
          if (!optional) names.push(field[1]);
          optional = false;
        }
      }
      return [match[1], names] as const;
    }),
  );

  const table = read("docs/architecture.md")
    .split("### Commands (window → service)\n")[1]
    ?.match(/^\|.*(?:\n\|.*)*/m)?.[0];
  assert.ok(table, "no table of commands in architecture.md");
  const rows = table.split("\n");
  // A row can name more than one command: "`Pause` / `Resume`".
  const named = rows.flatMap((row) =>
    [...row.split("|")[1].matchAll(/`(\w+)`/g)].map((match) => match[1]),
  );
  assert.deepEqual(
    variants.filter((variant) => !named.includes(variant)),
    [],
    "commands without a row in docs/architecture.md",
  );
  // The row that names a command names every field of it that cannot be
  // left out, too, so the table says what a valid command carries.
  assert.deepEqual(
    variants.flatMap((variant) => {
      // Only the row's first cell names the commands it is about; another
      // row's meaning can mention one in passing.
      const row = rows.find((row) => row.split("|")[1].includes(`\`${variant}\``));
      return (fields.get(variant) ?? [])
        .filter((field) => !row?.includes(field))
        .map((field) => `${variant} ${field}`);
    }),
    [],
    "fields without their name in the command's row in docs/architecture.md",
  );
});
