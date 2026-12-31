import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

// A settings file that cannot be loaded is replaced by the defaults without a
// word in the window. The troubleshooting page has to name what the service
// logs and keeps, and say how to find relays it no longer supervises.
const read = (path: string) => readFileSync(new URL(`../${path}`, import.meta.url), "utf8");

test("the troubleshooting page says what to do when the settings are lost", () => {
  const service = read("crates/forager-core/src/service/state_machine.rs");
  const relays = read("ui/relay-cards-model.ts");
  const page = read("docs/troubleshooting.md");
  const start = page.indexOf("\n## Forager forgot your settings\n");
  assert.ok(start >= 0, "docs/troubleshooting.md has no section for lost settings");
  const section = page.slice(start, page.indexOf("\n## ", start + 4));
  for (const [source, words] of [
    [service, "Ignoring unreadable settings"],
    [service, ".unreadable"],
    [relays, "Not started by Forager"],
  ] as const) {
    assert.ok(source.includes(words), `the app no longer says "${words}"`);
    assert.ok(section.includes(words), `the section does not say "${words}"`);
  }
  assert.ok(section.includes("hivectl relay stop <name>"));
  // Choosing another hive stops the relays of the one before, so the steps must
  // not send the reader through the hives to start relays on each.
  assert.match(section, /relays of one hive at a time/);
});
