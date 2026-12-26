import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

const read = (path: string): string => readFileSync(new URL(`../${path}`, import.meta.url), "utf8");
// The drawing without the size it is shown at.
const drawing = (path: string): string => read(path).replace(/<svg[^>]*>/, "");

test("the launcher, the window and the tray have the same icon", () => {
  const launcher = drawing("flatpak/icons/icon.svg");
  assert.equal(drawing("src-tauri/icons/icon.svg"), launcher);
  assert.equal(drawing("src-tauri/icons/tray/idle.svg"), launcher);
});

test("the icon is the orange hexagon of the sidebar", () => {
  const orange = /--brand: (#f\w+);/.exec(read("ui/app.css"))![1];
  assert.match(
    drawing("flatpak/icons/icon.svg"),
    new RegExp(`^\\s*<path d="M32 3 [^"]*" fill="${orange}"`),
  );
});
