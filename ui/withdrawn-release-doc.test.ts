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
  for (const step of [
    "Quit Forager",
    "sha256sum --check Forager-x86_64.flatpak.sha256",
    "flatpak uninstall --user io.github.hivecommons.Forager",
    "flatpak install --user ./Forager-x86_64.flatpak",
    "brew reinstall --cask hivecommons/hive/forager",
  ]) {
    assert.ok(section.includes(step), `the section does not say "${step}"`);
  }
  // Removing the app's data would lose the contributor's settings.
  assert.doesNotMatch(section, /uninstall[^\n`]*--delete-data/);

  const releasing = read("docs/releasing.md");
  assert.ok(
    releasing.includes("(troubleshooting.md#forager--has-a-known-problem)"),
    "docs/releasing.md does not point affected users to the downgrade steps",
  );
});

// A withdrawal that only touches GitHub leaves the Homebrew tap serving the
// faulty build: the procedure has to take it back there too.
test("the withdrawal procedure also takes the release back from the Homebrew tap", () => {
  const releasing = read("docs/releasing.md");
  const fail = releasing.indexOf("\n## Handle a failed release\n");
  assert.ok(fail >= 0, "docs/releasing.md has no failed-release section");
  assert.ok(releasing.slice(fail).includes("Withdraw the version from the Homebrew tap"));
});

// A test build reports the final release's version, so the procedure has to
// warn that listing it in known-bad-releases.json withdraws the final one too.
test("the withdrawal procedure says how to withdraw a test release", () => {
  const releasing = read("docs/releasing.md");
  const fail = releasing.indexOf("\n## Handle a failed release\n");
  assert.ok(fail >= 0, "docs/releasing.md has no failed-release section");
  const failed = releasing.slice(fail).replace(/\s+/g, " ");
  for (const warning of ["also withdraws the final one", "under a higher version"]) {
    assert.ok(failed.includes(warning), `the section does not say "${warning}"`);
  }
});
