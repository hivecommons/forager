import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

// The window shows a failed relay action in the service's words, without
// its code. A contributor looks those words up, so the troubleshooting page
// has to quote them as the service sends them.
const read = (path: string) => readFileSync(new URL(`../${path}`, import.meta.url), "utf8");

// Each sentence the service sends for a relay action that failed, up to the
// colon that what hivectl said follows.
const SENTENCES = [
  "The relay could not be started",
  "The relay's task could not be paused and is still running",
  "The paused task could not be continued",
  "The relay could not take new work again",
  "The relay could not be drained and may still take work",
  "The relay could not be stopped; it may still take work",
];

test("the troubleshooting page lists each failed relay action by the words the window shows", () => {
  const service =
    read("crates/forager-core/src/reason.rs") +
    read("crates/forager-core/src/service/state_machine.rs");
  const page = read("docs/troubleshooting.md");
  const section = page.slice(
    page.indexOf("\n## Relay verb failures\n"),
    page.indexOf('\n## "Not connected"\n'),
  );
  assert.ok(section.length > 0, 'docs/troubleshooting.md has no "Relay verb failures" section');
  for (const sentence of SENTENCES) {
    assert.ok(service.includes(`"${sentence}`), `the service does not send "${sentence}"`);
    assert.ok(
      section.includes(`"${sentence}`),
      `"Relay verb failures" in docs/troubleshooting.md does not quote "${sentence}"`,
    );
  }
});
