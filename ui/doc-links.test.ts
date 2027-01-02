// Links to a heading of a document of this repository, from the documents and
// from the app, lead to a heading that is there.
import assert from "node:assert/strict";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("..", import.meta.url));
const read = (path: string) => readFileSync(join(root, path), "utf8");
const filesOf = (folder: string, end: string) =>
  readdirSync(join(root, folder), { recursive: true, encoding: "utf8" })
    .filter((name) => name.endsWith(end) && !name.endsWith(`.test${end}`))
    .map((name) => join(folder, name));

/** The address GitHub gives a heading. */
const anchor = (heading: string) =>
  heading
    .trim()
    .toLowerCase()
    .replace(/[^\p{L}\p{N}\s_-]/gu, "")
    .replace(/\s/g, "-");

const headings = (path: string) =>
  [...read(path).matchAll(/^#+ (.+)$/gm)].map((match) => anchor(match[1]));

test("a link to a heading of a document leads to one that is there", () => {
  const links: { from: string; to: string; heading: string }[] = [];
  for (const from of ["README.md", "CONTRIBUTING.md", ...filesOf("docs", ".md")]) {
    for (const [, path, heading] of read(from).matchAll(/\]\(([^)#\s:]*)#([^)\s]+)\)/g)) {
      const to = path === "" ? from : relative(root, join(root, dirname(from), path));
      links.push({ from, to, heading });
    }
  }
  const address = /github\.com\/hivecommons\/forager\/blob\/main\/([\w./-]+\.md)#([\w-]+)/g;
  for (const from of [...filesOf("ui", ".ts"), ...filesOf("crates/forager-web/src", ".rs")]) {
    for (const [, to, heading] of read(from).matchAll(address)) links.push({ from, to, heading });
  }
  assert.ok(links.length > 0);
  assert.deepEqual(
    links.filter(
      ({ to, heading }) =>
        to.endsWith(".md") && !(existsSync(join(root, to)) && headings(to).includes(heading)),
    ),
    [],
  );
});
