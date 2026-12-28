import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { test } from "node:test";

const read = (path: string): string => readFileSync(new URL(`../${path}`, import.meta.url), "utf8");
// The drawing without the size it is shown at.
const drawing = (path: string): string => read(path).replace(/<svg[^>]*>/, "");

test("the launcher, the window and the tray have the same icon", () => {
  const launcher = drawing("flatpak/icons/icon.svg");
  assert.equal(drawing("src-tauri/icons/icon.svg"), launcher);
  assert.equal(drawing("src-tauri/icons/tray/idle.svg"), launcher);
});

test("every page with a sidebar shows the app's icon in it", () => {
  const pages = readdirSync(new URL(".", import.meta.url)).filter((name) => name.endsWith(".html"));
  const sidebars = pages.filter((name) => read(`ui/${name}`).includes('class="sidebar"'));
  assert.ok(sidebars.length >= 8, String(sidebars));
  for (const name of sidebars)
    assert.match(read(`ui/${name}`), /<img class="sidebar-brand-mark" src="icon\.svg"/, name);
  // The build puts the launcher's own drawing beside the pages.
  assert.match(read("package.json"), /cp [^&]*src-tauri\/icons\/icon\.svg dist\//);
});

test("the icon has the orange of the brand", () => {
  const orange = /--brand: (#f\w+);/.exec(read("ui/app.css"))![1];
  assert.match(
    drawing("flatpak/icons/icon.svg"),
    new RegExp(`^\\s*<path d="M32 3 [^"]*" fill="${orange}"`),
  );
});
