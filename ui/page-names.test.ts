import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { test } from "node:test";

// The names contributors see for the pages, in the window and in the documents.
const ui = new URL("./", import.meta.url);
const read = (path: string) => readFileSync(new URL(path, ui), "utf8");

test("every page's title is Forager, or Forager, a long dash and the page's name", () => {
  const titles = readdirSync(ui)
    .filter((name) => name.endsWith(".html"))
    .map((name) => `${name}: ${/<title>(.*)<\/title>/.exec(read(name))?.[1]}`);
  assert.ok(titles.length > 0);
  assert.deepEqual(
    titles.filter((title) => !/: Forager( — .+)?$/.test(title)),
    [],
  );
});

test("what contributors read calls the page Status, not Simple View", () => {
  const texts = [
    "../README.md",
    "../docs/using-forager.md",
    "../docs/getting-started.md",
    "../flatpak/io.github.hivecommons.Forager.metainfo.xml",
  ];
  assert.deepEqual(
    texts.filter((path) => /simple\s+view/i.test(read(path))),
    [],
  );
});

test("the screen and the document say the same about starting at login", () => {
  const sentence = /There is no in-app control for start-at-login yet[^."\n]*\./;
  const screen = sentence.exec(read("permissions.ts"))?.[0];
  assert.equal(
    screen,
    "There is no in-app control for start-at-login yet: the Preferences page does not have one.",
  );
  assert.equal(sentence.exec(read("../docs/permissions.md"))?.[0], screen);
});
