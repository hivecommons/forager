import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { test } from "node:test";
import { wornSkin } from "./skin.ts";

test("the skin follows the hive until one is chosen for every hive", () => {
  const one = wornSkin({ hive: { hub_url: "wss://one.example/contribute" } });
  const two = wornSkin({ hive: { hub_url: "wss://two.example/contribute" } });
  assert.notEqual(one, two);
  assert.equal(wornSkin({ skin: "nord", hive: { hub_url: "wss://one.example" } }), "nord");
  assert.equal(wornSkin({ skin: "nord", hive: null }), "nord");
});

test("a hive whose address was not accepted has no skin until it is", () => {
  const hive = { hub_url: "ws://one.example/contribute" };
  assert.equal(wornSkin({ hive, http_unaccepted: true }), "hive");
  assert.notEqual(wornSkin({ hive, http_unaccepted: true }), wornSkin({ hive }));
});

test("every page loads the skin after Forager's own values", () => {
  const pages = readdirSync(".").filter((file) => file.endsWith(".html") && file !== "index.html");
  assert.ok(pages.length > 9);
  for (const page of pages) {
    const links = readFileSync(page, "utf8").match(/<link rel="stylesheet"[^>]*>/g) ?? [];
    const own = links.findIndex((link) => link.includes("./app.css"));
    const skin = links.findIndex((link) => link.includes("./skin.css"));
    assert.ok(own !== -1 && skin > own, page);
  }
});
