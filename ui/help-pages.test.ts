import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { test } from "node:test";
import { renderMarkdown } from "../scripts/build-help.mjs";

// The help pages are the documents in docs/ that a contributor reads, built
// into the app as HTML. The last three tests run after `npm run build`.
const dist = new URL("../dist/", import.meta.url);
const docs = new URL("../docs/", import.meta.url);
const PAGES = ["getting-started", "troubleshooting", "permissions", "what-you-agreed-to"];
const GITHUB = "https://github.com/hivecommons/forager/blob/main/";
const REPORT = "https://github.com/hivecommons/forager/issues/new/choose";

// Each document is built twice: for the Help window, in dist/help/, and into
// the Help page of the app window. `topic` is the file of another document.
const windowFile = (page: string) => `${page}.html`;
const appFile = (page: string) => (page === "getting-started" ? "help.html" : `help-${page}.html`);
const BUILT = PAGES.flatMap((page) => [
  { page, name: `help/${windowFile(page)}`, topic: windowFile, styles: "../" },
  { page, name: appFile(page), topic: appFile, styles: "./" },
]);

test("help pages: each kind of Markdown the documents use becomes HTML", () => {
  const markdown = [
    "# Help: a title",
    "",
    "Plain text with **bold over",
    "two lines**, *emphasis*, 2 * 3 * 4, `code <kept> **as is**` and a",
    "[link](#a-section).",
    "",
    "## A section",
    "",
    "**Details:**",
    "- First item,",
    "  continued on a second line",
    "- Second item with `a <tag>` & an ampersand",
    "",
    "1. Step one",
    "",
    "2. Step two,",
    "   continued",
    "",
    "---",
    "",
    '### `CODE_NAME` — "Quoted words"',
    "",
    "| Text shown | What to do |",
    "| --- | --- |",
    '| "It broke" | run `fix it` |',
    "",
    "See [the other page](permissions.md#a-heading), [the README](../README.md#logs),",
    "[a folder](hive-changes/README.md) and [this page](troubleshooting.md).",
    "",
    "## A section",
    "",
  ].join("\n");
  const html = [
    '<h1 id="help-a-title">Help: a title</h1>',
    '<p>Plain text with <strong>bold over two lines</strong>, <em>emphasis</em>, 2 * 3 * 4, <code>code &lt;kept&gt; **as is**</code> and a <a href="#a-section">link</a>.</p>',
    '<h2 id="a-section">A section</h2>',
    "<p><strong>Details:</strong></p>",
    "<ul>",
    "<li>First item, continued on a second line</li>",
    "<li>Second item with <code>a &lt;tag&gt;</code> &amp; an ampersand</li>",
    "</ul>",
    "<ol>",
    "<li>Step one</li>",
    "<li>Step two, continued</li>",
    "</ol>",
    "<hr />",
    '<h3 id="code_name--quoted-words"><code>CODE_NAME</code> — &quot;Quoted words&quot;</h3>',
    "<table>",
    "<thead>",
    "<tr><th>Text shown</th><th>What to do</th></tr>",
    "</thead>",
    "<tbody>",
    "<tr><td>&quot;It broke&quot;</td><td>run <code>fix it</code></td></tr>",
    "</tbody>",
    "</table>",
    `<p>See <a href="permissions.html#a-heading">the other page</a>, <a href="${GITHUB}README.md#logs">the README</a>, <a href="${GITHUB}docs/hive-changes/README.md">a folder</a> and <a href="troubleshooting.html">this page</a>.</p>`,
    '<h2 id="a-section-1">A section</h2>',
  ].join("\n");
  assert.deepEqual(renderMarkdown(markdown, "troubleshooting"), { title: "Help: a title", html });
});

test("help pages: a heading gets the id GitHub gives it", () => {
  // Each id is the one github.com shows for that heading of the documents.
  const headings = [
    ["## 2. Consent: what Forager will do", "2-consent-what-forager-will-do"],
    [
      '### `FEATURE_MISSING` — "This hivectl cannot …" / "Hive cannot …"',
      "feature_missing--this-hivectl-cannot---hive-cannot-",
    ],
    [
      '### `ROLE_REFUSED` — "The hive refused this relay\'s agent role"',
      "role_refused--the-hive-refused-this-relays-agent-role",
    ],
    ['## "Not connected"', "not-connected"],
    ["## hive configuration directory (~/.config/hive)", "hive-configuration-directory-confighive"],
    [
      "## Local Unix socket ($XDG_RUNTIME_DIR/forager/)",
      "local-unix-socket-xdg_runtime_dirforager",
    ],
  ];
  for (const [heading, id] of headings) {
    const { html } = renderMarkdown(`${heading}\n`, "troubleshooting");
    assert.equal(html.match(/ id="([^"]*)"/)?.[1], id, heading);
  }
});

test("help pages: Markdown the builder cannot show stops the build", () => {
  const refused = [
    "```sh\nls\n```",
    "> A quotation",
    "![A picture](picture.png)",
    "<details>Hidden</details>",
    "- An item\n  - An item inside it",
    "* An item marked with a star",
    "A heading with a line under it\n---",
    "| A table | with no |\n| row of | dashes |",
  ];
  for (const markdown of refused) {
    assert.throws(
      () => renderMarkdown(`A paragraph.\n\n${markdown}\n`, "permissions"),
      /^Error: docs\/permissions\.md line [34]: the help pages cannot show this Markdown: /,
      markdown,
    );
  }
});

for (const { page, name, topic, styles } of BUILT) {
  test(`help pages: ${name} is built from docs/${page}.md`, () => {
    const file = new URL(name, dist);
    assert.ok(existsSync(file), `${name} is missing from dist`);
    const html = readFileSync(file, "utf8");
    const markdown = readFileSync(new URL(`${page}.md`, docs), "utf8");

    // Every heading of the document is on the page, one level down because the
    // page's own heading is "Help", and has an id of its own.
    for (const level of [1, 2, 3]) {
      const written = markdown.match(new RegExp(`^${"#".repeat(level)} `, "gm"))?.length ?? 0;
      const built = html.match(new RegExp(`<h${level + 1} id="[^"]+">`, "g"))?.length ?? 0;
      assert.equal(built, written, `<h${level}> headings on ${name}`);
    }
    assert.equal(html.match(/<h1\b/g)?.length, 1, `<h1> headings on ${name}`);
    const ids = [...html.matchAll(/ id="([^"]*)"/g)].map((match) => match[1]);
    assert.deepEqual(ids, [...new Set(ids)], `an id is on ${name} twice`);
    const title = topic === windowFile ? `Help — ${markdown.match(/^# (.+)$/m)?.[1]}` : "— Help";
    assert.ok(html.includes(`<title>Forager ${title}</title>`), `the title of ${name}`);

    // No Markdown is left on the page as text.
    assert.equal(html.match(/\*\*|\]\(|`/)?.[0], undefined, `Markdown left on ${name}`);

    // The page has a menu of all the help pages and marks itself in it.
    for (const other of PAGES) {
      const current = other === page ? ' aria-current="true"' : "";
      assert.ok(
        html.includes(`<a class="nav-item nav-item-small" href="${topic(other)}"${current}>`),
        `${name} has no menu entry for ${topic(other)}`,
      );
    }

    // Every link and stylesheet leads to a built file, and to a heading in it.
    const links = [...html.matchAll(/ href="([^"]*)"/g)].map((match) => match[1]);
    for (const file of [`${styles}app.css`, `${styles}help.css`, REPORT]) {
      assert.ok(links.includes(file), `${name} has no link to ${file}`);
    }
    for (const href of links.filter((href) => !href.startsWith(GITHUB) && href !== REPORT)) {
      assert.doesNotMatch(href, /^[a-z]+:|\.md(#|$)/, `${name} links to ${href}`);
      const [path, id] = href.split("#");
      const target = path === "" ? file : new URL(path, file);
      assert.ok(existsSync(target), `${name} links to ${href}, which is missing from dist`);
      if (id) {
        assert.ok(
          readFileSync(target, "utf8").includes(` id="${id}"`),
          `${name} links to ${href}, and no heading there has that id`,
        );
      }
    }
  });
}
