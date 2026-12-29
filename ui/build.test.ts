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

test("the permissions say what the setup checks run on the computer", () => {
  for (const file of ["permissions.ts", "../docs/permissions.md"]) {
    const text = readFileSync(new URL(file, ui), "utf8");
    for (const part of [
      "podman info, docker info and podman version",
      "/etc/os-release",
      "/run/ostree-booted",
      "for hivectl and claude on your PATH and in ~/.local/bin",
    ])
      assert.ok(text.includes(part), `${file} does not name ${part}`);
    assert.ok(!text.includes("podman version / docker version"), `${file} names the old checks`);
  }
});

test("the permissions name only the notifications that Forager sends", () => {
  const files = ["permissions.ts", "../docs/permissions.md", "prototype/app-permissions.html"];
  for (const file of files) {
    const text = readFileSync(new URL(file, ui), "utf8").replace(/\s+/g, " ");
    assert.ok(
      text.includes(
        "when a sign-in has ended, when a paused task is handed back to the hive and when the running version was withdrawn",
      ),
      `${file} does not say when Forager shows a notification`,
    );
    assert.doesNotMatch(
      text,
      /quota reserve reached|task completion|Task completed|Update available/i,
    );
  }
});

test("the prototype of the permissions does not say that all traffic is HTTPS", () => {
  const page = readFileSync(new URL("prototype/app-permissions.html", ui), "utf8");
  assert.doesNotMatch(page, /All traffic is HTTPS|HTTPS only/);
});
