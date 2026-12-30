import assert from "node:assert/strict";
import { test } from "node:test";
import { carryingHive, linkedHive } from "./linked-hive.ts";

// The hive a link named travels in the address of the pages on the way to
// the Hives page, and each of them passes it on.

const BEES = "https://hub.example/bees";

test("the hive a link named is read from the page's address", () => {
  assert.equal(linkedHive(`?hive=${encodeURIComponent(BEES)}`), BEES);
  assert.equal(linkedHive(`?from=welcome&hive=${encodeURIComponent(BEES)}`), BEES);
  // An address the link left plain still reads as itself.
  assert.equal(linkedHive(`?hive=${BEES}`), BEES);
});

test("no hive is named without the parameter, or with an empty one", () => {
  assert.equal(linkedHive(""), null);
  assert.equal(linkedHive("?from=welcome"), null);
  assert.equal(linkedHive("?hive="), null);
});

test("the hive a link named stays in the next page's address", () => {
  assert.equal(
    carryingHive("choose-hive.html", BEES),
    `choose-hive.html?hive=${encodeURIComponent(BEES)}`,
  );
  assert.equal(
    carryingHive("first-run.html", BEES),
    `first-run.html?hive=${encodeURIComponent(BEES)}`,
  );
  // Nothing of the hive can end the parameter or name another page.
  const carried = carryingHive("choose-hive.html", `${BEES}?join=1#x`);
  assert.equal(carried.match(/\?hive=([^&]*)$/)?.[1], encodeURIComponent(`${BEES}?join=1#x`));
});

test("a page that no link reached addresses as it did before", () => {
  assert.equal(carryingHive("choose-hive.html", null), "choose-hive.html");
  assert.equal(carryingHive("first-run.html", null), "first-run.html");
});
