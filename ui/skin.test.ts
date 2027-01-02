import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { test } from "node:test";
import { OF_THE_HIVE, skinFollower, wornSkin } from "./skin.ts";

test("the skin follows the hive until one is chosen for every hive", () => {
  const one = wornSkin({ hive: { hub_url: "wss://one.example/contribute" } });
  const two = wornSkin({ hive: { hub_url: "wss://two.example/contribute" } });
  assert.notEqual(one, two);
  assert.equal(wornSkin({ skin: "nord", hive: { hub_url: "wss://one.example" } }), "nord");
  assert.equal(wornSkin({ skin: "nord", hive: null }), "nord");
});

test("a hive whose address was not accepted has no skin until it is", () => {
  const hive = { hub_url: "ws://one.example/contribute" };
  assert.equal(wornSkin({ hive, http_unaccepted: true }), OF_THE_HIVE);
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

test("every page but that of a live session loads the module that keeps the skin current", () => {
  const pages = readdirSync(".").filter((file) => file.endsWith(".html") && file !== "index.html");
  for (const page of pages) {
    const html = readFileSync(page, "utf8");
    const loads = html.includes('<script type="module" src="./wear-skin.js"></script>');
    assert.equal(loads, page !== "session.html", page);
  }
});

test("a page puts its skin on again when the choice changes, and only then", () => {
  let put = 0;
  const follower = skinFollower(() => put++);
  follower.state({ skin: "nord" });
  follower.state({ skin: "nord" });
  assert.equal(put, 0);
  follower.state({ skin: "terminal" });
  assert.equal(put, 1);
});

test("a page puts its skin on again when the service answers after it did not", () => {
  // A page opened while the service did not answer got Forager's own look
  // from the server, whatever skin is chosen (#976).
  let put = 0;
  const follower = skinFollower(() => put++);
  follower.disconnected();
  follower.state({ skin: "nord" });
  assert.equal(put, 1);
  follower.state({ skin: "nord" });
  assert.equal(put, 1);

  follower.disconnected();
  follower.state({ skin: "nord" });
  assert.equal(put, 2);
});
