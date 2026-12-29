import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { test } from "node:test";

// Forager is installed from this repository's releases and is never submitted
// to Flathub. Its Flatpak still gets the GNOME runtime from there, so the name
// stays in the packaging scripts.
const at = (path: string) => new URL(`../${path}`, import.meta.url);
const read = (path: string) => readFileSync(at(path), "utf8");

test("nothing that prepares a Flathub submission is in the repository", () => {
  const left = [
    ".github/workflows/flathub-check.yml",
    "docs/flathub.md",
    "flatpak/flathub",
    "scripts/check-flathub-manifest.sh",
    "scripts/update-flathub-manifest.sh",
  ].filter((path) => existsSync(at(path)));
  assert.deepEqual(left, []);
  assert.ok(!read("scripts/build-linux.sh").includes("--flathub"));
});

test("the documents do not send anyone to Flathub for Forager", () => {
  for (const path of [
    "README.md",
    "docs/releasing.md",
    "docs/testing.md",
    "docs/troubleshooting.md",
    "docs/spikes/flatpak-host-access.md",
    "scripts/capture-screenshot.mjs",
  ]) {
    const text = read(path);
    assert.ok(!text.includes("flathub.md"), `${path} names docs/flathub.md`);
    assert.doesNotMatch(text, /install from Flathub|Submit to Flathub/, path);
  }
  assert.ok(
    read("docs/releasing.md").includes("will not be submitted to Flathub"),
    "docs/releasing.md does not say that Forager will not be submitted to Flathub",
  );
});

test("what the Flathub check also did is kept", () => {
  assert.ok(
    read("scripts/package-flatpak.sh").includes("appstreamcli validate --no-net"),
    "the packaging script does not validate the metainfo",
  );
  assert.ok(
    read("docs/releasing.md").includes("node scripts/capture-screenshot.mjs"),
    "docs/releasing.md does not say how to refresh the screenshot",
  );
});
