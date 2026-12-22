import assert from "node:assert/strict";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { test } from "node:test";

// Runs after `npm run build`.
const ui = new URL("./", import.meta.url);
const dist = new URL("../dist/", import.meta.url);

for (const page of readdirSync(ui).filter((name) => name.endsWith(".html"))) {
  test(`${page} is built with every file it loads`, () => {
    assert.ok(existsSync(new URL(page, dist)), `${page} is missing from dist`);
    const html = readFileSync(new URL(page, dist), "utf8");
    for (const [, file] of html.matchAll(/(?:href|src)="\.\/([^"]+)"/g)) {
      assert.ok(
        existsSync(new URL(file, dist)),
        `${page} loads ${file}, which is missing from dist`,
      );
    }
  });
}

test("the permissions screen lists the same permissions as the document", () => {
  const names = (text: string, pattern: RegExp) =>
    [...text.matchAll(pattern)].map((match) => match[1]);
  const screen = names(
    readFileSync(new URL("permissions.ts", ui), "utf8"),
    /^    name: "(.+)",$/gm,
  );
  const document = names(
    readFileSync(new URL("../docs/permissions.md", ui), "utf8"),
    /^## (.+)$/gm,
  );
  assert.ok(screen.length > 0);
  assert.deepEqual(screen, document);
});
