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

// The page says it lists the reason codes the app surfaces today, so a
// code Reason::code() can return with no section of its own sends a
// contributor to a page that does not name their problem. The codes are
// read straight from `Reason::code()`, so a new reason fails this test
// until the page gains its section.
test("the troubleshooting page has a section for every reason code", () => {
  const reason = read("crates/forager-core/src/reason.rs");
  const code = reason.slice(
    reason.indexOf("pub fn code(&self)"),
    reason.indexOf("pub fn text(&self)"),
  );
  const codes = [...code.matchAll(/=> "([A-Z_]+)"/g)].map((match) => match[1]);
  assert.ok(codes.length > 0, "no reason codes found in reason.rs");
  const page = read("docs/troubleshooting.md");
  for (const reasonCode of codes) {
    assert.ok(
      page.includes(`### \`${reasonCode}\``),
      `docs/troubleshooting.md has no "### \`${reasonCode}\`" heading`,
    );
  }
});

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

// Adding and removing a named relay are on the Relays page too. The window
// says them in its own words, and the service logs them in the words the
// table quotes, so both have to stay what the table says.
test("the troubleshooting page lists a failed add and remove of a relay", () => {
  const service = read("crates/forager-core/src/service/state_machine.rs");
  const relays = read("ui/relays.ts");
  const page = read("docs/troubleshooting.md");
  const section = page.slice(
    page.indexOf("\n## Relay verb failures\n"),
    page.indexOf('\n## "Not connected"\n'),
  );
  assert.ok(section.length > 0, 'docs/troubleshooting.md has no "Relay verb failures" section');
  for (const [windowSays, logSays] of [
    ["Could not add", "could not add the relay"],
    ["Could not remove", "could not remove the relay"],
  ] as const) {
    assert.ok(relays.includes(windowSays), `ui/relays.ts does not say "${windowSays}"`);
    assert.ok(service.includes(`"${logSays}`), `the service does not log "${logSays}"`);
    assert.ok(
      section.includes(`"${windowSays}`),
      `"Relay verb failures" in docs/troubleshooting.md does not quote "${windowSays}"`,
    );
    assert.ok(
      section.includes(`"${logSays}`),
      `"Relay verb failures" in docs/troubleshooting.md does not quote "${logSays}"`,
    );
  }
});

// The update-check failure line is not a reason code, so the reason-code
// tests do not cover it; the page has to quote it as the window shows it.
test("the troubleshooting page has a section for the update-check failure line", () => {
  const window = read("ui/relay-status.ts");
  const page = read("docs/troubleshooting.md");
  assert.ok(window.includes("Cannot check for Forager updates"), "the window's words changed");
  assert.ok(
    page.includes('\n## "Cannot check for Forager updates"\n'),
    'docs/troubleshooting.md has no section for "Cannot check for Forager updates"',
  );
});
