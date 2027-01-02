import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

// A withdrawn release tells the contributor to install another version. An
// ordinary update does not move backwards, so the troubleshooting page has to
// say how to go back, under the words the window shows.
const read = (path: string) => readFileSync(new URL(`../${path}`, import.meta.url), "utf8");

test("the troubleshooting page says how to leave a withdrawn release", () => {
  const window = read("ui/relay-status.ts");
  const page = read("docs/troubleshooting.md");
  assert.ok(window.includes("has a known problem; install"), "the window's words changed");
  const start = page.indexOf('\n## "Forager … has a known problem"\n');
  assert.ok(start >= 0, "docs/troubleshooting.md has no section for a withdrawn release");
  const section = page.slice(start, page.indexOf("\n## ", start + 4));
  // The page quotes the window's words, which name where Y comes from.
  assert.ok(
    section.includes("install Y from Forager's releases page"),
    "the section does not quote the window's words",
  );
  for (const step of [
    "Quit Forager",
    "github.com/hivecommons/forager/releases",
    "scripts/install.sh",
    "FORAGER_RELEASE_URL=https://github.com/hivecommons/forager/releases/download/vY",
    "forager-web",
    "keeps your settings",
  ]) {
    assert.ok(section.includes(step), `the section does not say "${step}"`);
  }
  // The Flatpak build is retired, but the published releases still carry its
  // bundles, and those installs hear the withdrawal warning too: the section
  // has to say where they go — the migration guide, with the pinned install
  // command the browser entry above shows as the destination.
  for (const step of [
    "**Flatpak:**",
    "browser.md#moving-an-older-installation",
    "flatpak uninstall io.github.hivecommons.Forager",
    "`FORAGER_RELEASE_URL`-pinned command above",
  ]) {
    assert.ok(section.includes(step), `the section does not say "${step}"`);
  }
  const browser = read("docs/browser.md");
  assert.ok(
    browser.includes("\n## Moving an older installation\n"),
    "docs/browser.md no longer has the section the Flatpak entry links",
  );
  // The browser-version downgrade uses the same FORAGER_RELEASE_URL form as docs/testing.md.
  const testing = read("docs/testing.md");
  assert.ok(
    testing.includes(
      "scripts/install.sh | FORAGER_RELEASE_URL=https://github.com/hivecommons/forager/releases/download/",
    ),
    "docs/testing.md changed the install.sh FORAGER_RELEASE_URL form",
  );
  // Removing the app's data would lose the contributor's settings.
  assert.doesNotMatch(section, /uninstall[^\n`]*--delete-data/);

  const releasing = read("docs/releasing.md");
  assert.ok(
    releasing.includes("(troubleshooting.md#forager--has-a-known-problem)"),
    "docs/releasing.md does not point affected users to the downgrade steps",
  );
});

// Every build has a number of its own, so the procedure has to say that
// listing a faulty test release in known-bad-releases.json withdraws only
// that test build: an app running it is told about the next full release.
test("the withdrawal procedure says how to withdraw a test release", () => {
  const releasing = read("docs/releasing.md");
  const fail = releasing.indexOf("\n## Handle a failed release\n");
  assert.ok(fail >= 0, "docs/releasing.md has no failed-release section");
  const failed = releasing.slice(fail).replace(/\s+/g, " ");
  for (const warning of ["withdraws only that test build", "the next full release"]) {
    assert.ok(failed.includes(warning), `the section does not say "${warning}"`);
  }
});
