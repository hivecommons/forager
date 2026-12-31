import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

// "Help with this page" on Status opens this section, so it has to say what
// the page has.
test("the help of the Status page names what is on the page", () => {
  const page = [
    "simple-view.html",
    "simple-view.ts",
    "simple-view-cards.ts",
    "simple-view-dialogs.ts",
    "simple-view-relays.ts",
    "all-relays.ts",
    "relay-cards.ts",
  ]
    .map((name) => readFileSync(new URL(name, import.meta.url), "utf8"))
    .join("\n");
  const guide = readFileSync(new URL("../docs/getting-started.md", import.meta.url), "utf8");
  const section = guide.split(/^## /m).find((text) => text.startsWith("The Status page\n")) ?? "";
  const named = [
    "Start contributing",
    "Choose a hive",
    "Restart service",
    "Keep contributing",
    "Pause",
    "No new tasks",
    "Stop contributing",
    "Open session",
    "Sign in to agy",
    "All relays",
    "Stop all",
    "Add or remove a relay",
    "Stop this relay",
    "Recent work",
    "See all",
    "Details",
  ];
  for (const name of named) {
    assert.ok(page.includes(name), `${name} is not on the page any more`);
    assert.ok(
      section.replace(/\s+/g, " ").includes(`**${name}**`),
      `the help does not name ${name}`,
    );
  }
});
