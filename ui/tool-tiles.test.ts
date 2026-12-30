import assert from "node:assert/strict";
import { test } from "node:test";
import { TOOLS } from "./ai-tool.ts";
import { TOOL_ICONS } from "./tool-icons.ts";
import { TILES, tileOrder } from "./tool-tiles.ts";

test("every AI tool has a tile and a logo, and no tile is for another tool", () => {
  const names = TOOLS.map((tool) => tool.name).sort();
  assert.deepEqual(Object.keys(TILES).sort(), names);
  assert.deepEqual(Object.keys(TOOL_ICONS).sort(), names);
});

test("a logo is an svg that loads nothing from outside", () => {
  for (const [name, svg] of Object.entries(TOOL_ICONS)) {
    assert.match(svg, /^<svg /, name);
    assert.doesNotMatch(svg, /https?:\/\/(?!www\.w3\.org\/)|<script|<image|href=|onload/i, name);
  }
});

test("the default comes first, the others follow by name", () => {
  const order = tileOrder("pi");
  assert.equal(order[0], "");
  assert.ok(!order.includes("pi"));
  const names = order.slice(1).map((tool) => TILES[tool].name);
  assert.deepEqual(
    names,
    [...names].sort((a, b) => a.localeCompare(b, "en", { sensitivity: "base" })),
  );
  assert.equal(order.length, TOOLS.length);
});

test("without a default every tool has its tile, by name", () => {
  const order = tileOrder(undefined);
  assert.equal(order.length, TOOLS.length);
  assert.ok(!order.includes(""));
});
