import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { test } from "node:test";
import { PAGES } from "../scripts/build-help.mjs";

// "Help with this page" opens a help page, and a section of it, in the Help
// window. The help pages are built from docs/, so a heading
// renamed there changes the id a page asks for. Runs after `npm run build`.
const ui = new URL("./", import.meta.url);
const dist = new URL("../dist/", import.meta.url);
const built = PAGES.map(({ name }) => name);

// The pages of the app that have the control.
const WITH_HELP = [
  "simple-view.html",
  "activity.html",
  "first-run.html",
  "relay-settings.html",
  "choose-hive.html",
  "consent.html",
  "permissions.html",
  "relays.html",
  "feedback.html",
  "preferences.html",
];

const SIDEBAR = /<header class="sidebar">[\s\S]*?<\/header>/;

for (const page of WITH_HELP) {
  test(`${page}: "Help with this page" opens a help page and a section that are built`, () => {
    const html = readFileSync(new URL(page, ui), "utf8");
    // The sidebar has a Help entry of its own, tested below.
    const content = html.replace(SIDEBAR, "");
    const controls = content.match(/<button\b[^>]*\bdata-help-page="[^>]*>/g) ?? [];
    assert.equal(controls.length, 1, `"Help with this page" buttons on ${page}`);
    const helpPage = controls[0].match(/\bdata-help-page="([^"]*)"/)?.[1] ?? "";
    const section = controls[0].match(/\bdata-help-section="([^"]*)"/)?.[1];

    assert.ok(built.includes(helpPage), `${page} asks for the help page "${helpPage}"`);
    const file = new URL(`help/${helpPage}.html`, dist);
    assert.ok(existsSync(file), `help/${helpPage}.html is missing from dist`);
    if (section !== undefined) {
      // The characters the Help tab accepts in a section.
      assert.match(section, /^[a-z0-9_-]+$/, `${page} asks for the section "${section}"`);
      assert.ok(
        readFileSync(file, "utf8").includes(` id="${section}"`),
        `${page} asks for help/${helpPage}.html#${section}, and no heading there has that id`,
      );
    }

    assert.ok(
      html.includes('<script type="module" src="./help-link.js"></script>'),
      `${page} does not load ./help-link.js`,
    );
  });
}

test("the sidebar's Help entry leads to the Help page, which is built", () => {
  const html = readFileSync(new URL("simple-view.html", ui), "utf8");
  const sidebar = html.match(SIDEBAR)?.[0] ?? "";
  const asked = [...sidebar.matchAll(/\bhref="(help[^"]*)"/g)].map((match) => match[1]);
  assert.deepEqual(asked, ["help.html"]);
  assert.ok(existsSync(new URL(asked[0], dist)), `${asked[0]} is missing from dist`);
});

test("the Help tab opens the help pages the build makes, and no other", () => {
  const rust = readFileSync(new URL("../crates/forager-web/src/commands.rs", ui), "utf8");
  const list = rust.match(/^const HELP_PAGES: \[&str; \d+\] = \[([\s\S]*?)\];$/m)?.[1] ?? "";
  const accepted = [...list.matchAll(/"([^"]*)"/g)].map((match) => match[1]);
  assert.deepEqual(accepted, built);
});
