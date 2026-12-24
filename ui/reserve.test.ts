// The choices of "Keep for myself" on the Choose a hive page. The functions
// are read from the module as a whole, so a missing one fails its own test.

import assert from "node:assert/strict";
import { test } from "node:test";
import * as choice from "./hive-choice.ts";

test("the shares to keep are 0% to 50%, with a saved one between them in its place", () => {
  assert.equal(typeof choice.reserveOptions, "function", "reserveOptions is missing");
  assert.deepEqual(choice.reserveOptions(20), [0, 10, 20, 30, 40, 50]);
  assert.deepEqual(choice.reserveOptions(0), [0, 10, 20, 30, 40, 50]);
  assert.deepEqual(choice.reserveOptions(35), [0, 10, 20, 30, 35, 40, 50]);
  assert.deepEqual(choice.reserveOptions(100), [0, 10, 20, 30, 40, 50, 100]);
});
