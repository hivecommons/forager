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
    "flatpak update --commit=COMMIT io.github.hivecommons.Forager",
    "flatpak mask --remove io.github.hivecommons.Forager",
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

// A withdrawal that only touches GitHub leaves Flathub serving the faulty
// build: the procedure in releasing.md has to pull the release back there,
// and the Flathub path in the troubleshooting section has to send people
// through an ordinary update before the commit-pinning escape hatch.
test("the withdrawal procedure also pulls the release back on Flathub", () => {
  const releasing = read("docs/releasing.md");
  const fail = releasing.indexOf("\n## Handle a failed release\n");
  assert.ok(fail >= 0, "docs/releasing.md has no failed-release section");
  const end = releasing.indexOf("\n## ", fail + 4);
  const failed = releasing.slice(fail, end < 0 ? undefined : end);
  for (const step of [
    "scripts/update-flathub-manifest.sh",
    "flathub/io.github.hivecommons.Forager",
  ]) {
    assert.ok(failed.includes(step), `the section does not say "${step}"`);
  }

  const page = read("docs/troubleshooting.md");
  const known = page.indexOf('\n## "Forager … has a known problem"\n');
  assert.ok(known >= 0, "docs/troubleshooting.md has no section for a withdrawn release");
  const section = page.slice(known, page.indexOf("\n## ", known + 4));
  const flathub = section.indexOf("For an install from Flathub");
  assert.ok(flathub >= 0, "the section has no Flathub install path");
  const ordinary = section.indexOf("an ordinary update", flathub);
  assert.ok(ordinary >= 0, "the Flathub path does not tell users to try an ordinary update");
  const pin = section.indexOf("flatpak update --commit=COMMIT", flathub);
  assert.ok(pin >= 0, "the Flathub path does not pin an old commit");
  assert.ok(
    ordinary < pin,
    "the Flathub path must offer an ordinary update before pinning a commit",
  );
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
