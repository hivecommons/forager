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

test("the help says what the list of all relays has", () => {
  assert.ok(
    help("getting-started.md").includes(
      "**All relays** lists each relay with its task and any pull request it is repairing, or why it does nothing, and with its own buttons.",
    ),
  );
});
