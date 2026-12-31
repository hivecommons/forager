import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

const help = (page: string): string =>
  readFileSync(new URL(`../docs/${page}`, import.meta.url), "utf8").replace(/\s+/g, " ");

test("the help says which AI tools need a usage that can be measured", () => {
  const page = help("troubleshooting.md");
  assert.ok(
    page.includes(
      "This is only for tools that normally report it, such as Claude Code. Tools that never do, such as Pi, run with a limit on new tasks instead: see **Stop after**.",
    ),
    "QUOTA_UNMEASURABLE does not say that",
  );
  assert.ok(!page.includes("it will not run a tool whose quota it cannot see"));
});

test("the help says that a repair is finished too before the relay stops", () => {
  assert.ok(
    help("troubleshooting.md").includes(
      'After "Keep contributing" the relay still stops when its task is done, and a repair it is working on.',
    ),
  );
});

test("the help says what the first real test of an added relay asked for", () => {
  const page = help("getting-started.md");
  for (const said of [
    "If hivectl has another AI tool saved for the hive, a red line under **Start** says so, and **Start** is unavailable for the tool you chose.",
    "a red line under the choices says so",
    "For a relay you added, choose **Sign in** in its row on **Your relays** or **All relays**: it leads to the relay's own page, with the command.",
    "**Save** saves all of it and leads back to the page you came from, which says what was saved.",
    "While an added relay starts and no other one you added runs, the foot of the sidebar says so, with its name.",
  ])
    assert.ok(page.includes(said), said);
});

test("the help says what the card of a relay has", () => {
  assert.ok(
    help("getting-started.md").includes(
      'A card has the AI tool the relay runs, with "(saved for this hive)" when hivectl has one saved for the hive, its model and effort, its role and its state. While it works, the card has its task and any pull request it is repairing, with the time.',
    ),
  );
});
