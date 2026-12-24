// Builds the help pages: the user documents in docs/, as HTML. Each is built
// twice: in dist/help/ for the Help window, and into ui/help.html, the Help
// page of the app window, as dist/help.html and dist/help-<page>.html.
// `npm run build` runs it after the UI is compiled, so the app carries the
// documents of its own version and can show them without a network.
//
// It reads only the Markdown these documents use: headings, paragraphs,
// lists without nesting, tables, rules, and bold, emphasis, code and links
// inside a line. Other Markdown stops the build (see `refused`), so that a
// document never reaches the app half converted.
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

/** The documents that become help pages, in the order of the menu. */
export const PAGES = [
  { name: "getting-started", label: "Getting started" },
  { name: "troubleshooting", label: "Troubleshooting" },
  { name: "permissions", label: "Permissions" },
];

/** Where "Report a problem" leads: GitHub's page for a new issue. */
const REPORT = "https://github.com/hivecommons/forager/issues/new/choose";

/** Where a link to a file that is not a help page leads. */
const GITHUB = "https://github.com/hivecommons/forager/blob/main/";

/** Fenced code, quotations, pictures, HTML, `*` and `+` lists, nested lists. */
const UNSUPPORTED = /^(\s*(```|~~~|>|!\[|<[A-Za-z/!])|[*+] |\s+([-*+]|\d+\.) )/;

const escapeHtml = (text) =>
  text.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");

/** The id GitHub gives a heading, so a link written for GitHub works here. */
function headingId(text, used) {
  const base = text
    .toLowerCase()
    .replace(/[^\p{L}\p{M}\p{N}\p{Pc} -]/gu, "")
    .replace(/ /g, "-");
  let id = base;
  for (let n = 1; used.has(id); n++) id = `${base}-${n}`;
  used.add(id);
  return id;
}

/** Where a link written in docs/<page>.md leads from the help page. */
function linkTarget(href, page) {
  if (href.startsWith("#")) return href;
  const url = new URL(href, `${GITHUB}docs/${page}.md`);
  const hash = url.hash;
  url.hash = "";
  const helpPage = PAGES.find(({ name }) => url.href === `${GITHUB}docs/${name}.md`);
  return helpPage ? `${helpPage.name}.html${hash}` : `${url.href}${hash}`;
}

/** Bold, emphasis, code and links inside one block of text. */
function inline(text, page) {
  // Code is set aside first, so that nothing inside it is read as Markdown.
  const code = [];
  const html = escapeHtml(text)
    .replace(/`([^`]+)`/g, (_, body) => `\^@${code.push(body) - 1}\^@`)
    .replace(
      /\[([^\]]+)\]\(([^)\s]+)\)/g,
      (_, label, href) => `<a href="${linkTarget(href, page)}">${label}</a>`,
    )
    .replace(/\*\*(?=\S)([^*]+)(?<=\S)\*\*/g, "<strong>$1</strong>")
    .replace(/\*(?=\S)([^*]+)(?<=\S)\*/g, "<em>$1</em>");
  return html.replace(/\^@(\d+)\^@/g, (_, n) => `<code>${code[Number(n)]}</code>`);
}

/** Turn one document's Markdown into the title and the HTML of its help page. */
export function renderMarkdown(markdown, page) {
  const lines = markdown.split("\n");
  const refused = (n) =>
    new Error(
      `docs/${page}.md line ${n + 1}: the help pages cannot show this Markdown: ${lines[n]}`,
    );
  lines.forEach((line, n) => {
    // A line of dashes or equals signs under text is a heading on GitHub.
    const underline = /^(-{3,}|=+)\s*$/.test(line) && n > 0 && lines[n - 1].trim() !== "";
    if (UNSUPPORTED.test(line) || underline) throw refused(n);
  });

  const row = (line, tag) => {
    const cells = line
      .trim()
      .replace(/^\||\|$/g, "")
      .split("|");
    return `<tr>${cells.map((cell) => `<${tag}>${inline(cell.trim(), page)}</${tag}>`).join("")}</tr>`;
  };
  // The lines of HTML, and the heading ids given out so far.
  const blocks = [];
  const used = new Set();
  let title = "";
  let i = 0;
  while (i < lines.length) {
    const line = lines[i];
    const heading = /^(#{1,6}) (.+)$/.exec(line);
    if (line.trim() === "") {
      i++;
    } else if (heading) {
      const level = heading[1].length;
      if (level === 1 && title === "") title = heading[2];
      const id = headingId(heading[2], used);
      blocks.push(`<h${level} id="${id}">${inline(heading[2], page)}</h${level}>`);
      i++;
    } else if (/^-{3,}\s*$/.test(line)) {
      blocks.push("<hr />");
      i++;
    } else if (line.startsWith("|")) {
      // A table is a first row, a row of dashes, then the other rows.
      if (!/^\|[ :|-]+\|\s*$/.test(lines[i + 1] ?? "")) throw refused(i);
      blocks.push("<table>", "<thead>", row(line, "th"), "</thead>", "<tbody>");
      for (i += 2; i < lines.length && lines[i].startsWith("|"); i++) {
        blocks.push(row(lines[i], "td"));
      }
      blocks.push("</tbody>", "</table>");
    } else if (/^(- |\d+\. )/.test(line)) {
      const [tag, marker] = line.startsWith("- ") ? ["ul", /^- /] : ["ol", /^\d+\. /];
      const items = [];
      // A line that starts with spaces carries on the item above it, and an
      // empty line between two items does not end the list.
      for (; i < lines.length; i++) {
        if (marker.test(lines[i])) items.push(lines[i].replace(marker, ""));
        else if (/^ +\S/.test(lines[i])) items[items.length - 1] += ` ${lines[i].trim()}`;
        else if (lines[i].trim() !== "" || !marker.test(lines[i + 1] ?? "")) break;
      }
      const list = items.map((item) => `<li>${inline(item, page)}</li>`);
      blocks.push(`<${tag}>`, ...list, `</${tag}>`);
    } else {
      // A paragraph runs until an empty line or the start of another block.
      const text = [line.trim()];
      for (i++; i < lines.length && !/^(\s*$|#{1,6} |- |1\. |\|)/.test(lines[i]); i++) {
        text.push(lines[i].trim());
      }
      blocks.push(`<p>${inline(text.join(" "), page)}</p>`);
    }
  }
  return { title, html: blocks.join("\n") };
}

/** The file of the app window's Help page that shows the document `name`. */
const appFile = (name) => (name === PAGES[0].name ? "help.html" : `help-${name}.html`);

/** The file in help/ that shows the document `name` in the Help window. */
const windowFile = (name) => `${name}.html`;

/**
 * One list for each row of a table, with the name of the column above each
 * cell: beside the topics there is no room for columns.
 */
function rowLists(table) {
  const [names, ...rows] = [...table.matchAll(/<tr>(.*)<\/tr>/g)].map(([, row]) =>
    [...row.matchAll(/<t([hd])>(.*?)<\/t\1>/g)].map((cell) => cell[2]),
  );
  const list = (row) =>
    row.map((cell, n) => `<div><dt>${names[n]}</dt><dd>${cell}</dd></div>`).join("");
  return rows.map((row) => `<dl>${list(row)}</dl>`).join("\n");
}

/**
 * The list of topics and, beside it, the document `page`, for a page with
 * "Help" as its `<h1>`: the document's headings go down one level. `file`
 * gives the file a topic is in, and `before` comes above the document.
 */
function renderTopic(markdown, page, file, before = "") {
  const html = renderMarkdown(markdown, page)
    .html.replace(/<table>[^]*?<\/table>/g, rowLists)
    .replace(/<(\/?)h([1-5])\b/g, (_, end, level) => `<${end}h${Number(level) + 1}`)
    .replace(/ href="([a-z-]+)\.html(?=[#"])/g, (_, name) => ` href="${file(name)}`);
  const titleId = /<h2 id="([^"]+)"/.exec(html)?.[1];
  const topics = PAGES.map(({ name, label }) => {
    const current = name === page ? ' aria-current="true"' : "";
    return `<li><a class="nav-item nav-item-small" href="${file(name)}"${current}>${label}</a></li>`;
  });
  return [
    '<div class="help">',
    '<nav class="help-topics" aria-label="Help topics">',
    '<ul class="nav-list" role="list">',
    ...topics,
    "</ul>",
    '<p class="hint">These pages come with this version of Forager and work offline.</p>',
    `<p class="hint"><a href="${REPORT}">Report a problem</a></p>`,
    "</nav>",
    `<article class="card prose" aria-labelledby="${titleId}">`,
    `${before}${html}`,
    "</article>",
    "</div>",
  ].join("\n");
}

/** The page of the Help window for one document. */
export function renderHelpPage(markdown, page) {
  return [
    "<!doctype html>",
    '<html lang="en">',
    "  <head>",
    '    <meta charset="utf-8" />',
    '    <meta name="viewport" content="width=device-width, initial-scale=1" />',
    `    <title>Forager Help — ${escapeHtml(renderMarkdown(markdown, page).title)}</title>`,
    '    <link rel="stylesheet" href="../app.css" />',
    '    <link rel="stylesheet" href="../help.css" />',
    "  </head>",
    "  <body>",
    '    <main class="window">',
    '      <div class="window-body">',
    '        <header class="page-header"><h1 class="page-title">Help</h1></header>',
    renderTopic(markdown, page, windowFile),
    "      </div>",
    "    </main>",
    "  </body>",
    "</html>",
    "",
  ].join("\n");
}

/** The Help page of the app window for one document: ui/help.html with it filled in. */
function renderAppPage(template, markdown, page) {
  const place = "<!-- The topics and the document. -->";
  if (!template.includes(place)) throw new Error(`ui/help.html has no line ${place}`);
  // Hidden until ui/help.ts knows which page Help was opened from.
  const from = `<p class="hint" id="help-from" data-topic="${page}" hidden></p>\n`;
  return template.replace(place, () => renderTopic(markdown, page, appFile, from));
}

// Run as a script: write dist/help/<page>.html and the app window's Help page
// for each document.
if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const root = new URL("../", import.meta.url);
  const template = readFileSync(new URL("ui/help.html", root), "utf8");
  mkdirSync(new URL("dist/help/", root), { recursive: true });
  for (const { name } of PAGES) {
    const markdown = readFileSync(new URL(`docs/${name}.md`, root), "utf8");
    writeFileSync(new URL(`dist/help/${windowFile(name)}`, root), renderHelpPage(markdown, name));
    writeFileSync(new URL(`dist/${appFile(name)}`, root), renderAppPage(template, markdown, name));
  }
}
