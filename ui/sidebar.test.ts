import assert from "node:assert/strict";
import { test } from "node:test";
import { clockText } from "./clock.ts";
import {
  NORMAL_WIDTH,
  SMALLEST_WIDTH,
  clampWidth,
  largestWidth,
  parseStored,
  widthAfterKey,
} from "./sidebar.ts";

test("the menu keeps to a smallest and a largest width", () => {
  assert.equal(clampWidth(10, 1200), SMALLEST_WIDTH);
  assert.equal(clampWidth(5000, 1200), 600);
  assert.equal(clampWidth(300, 1200), 300);
  assert.equal(largestWidth(100), SMALLEST_WIDTH);
  assert.equal(clampWidth(NaN, 1200), NORMAL_WIDTH);
});

test("the arrow keys move the edge, Enter goes back to the normal width", () => {
  assert.equal(widthAfterKey("ArrowRight", 200, 1200), 216);
  assert.equal(widthAfterKey("ArrowLeft", 200, 1200), 184);
  assert.equal(widthAfterKey("ArrowLeft", SMALLEST_WIDTH, 1200), SMALLEST_WIDTH);
  assert.equal(widthAfterKey("Enter", 400, 1200), NORMAL_WIDTH);
  assert.equal(widthAfterKey("Home", 400, 1200), SMALLEST_WIDTH);
  assert.equal(widthAfterKey("End", 400, 1200), 600);
  assert.equal(widthAfterKey("a", 400, 1200), null);
});

test("only a whole number is taken from the stored width", () => {
  assert.equal(parseStored("240"), 240);
  assert.equal(parseStored(null), null);
  assert.equal(parseStored("12px"), null);
  assert.equal(parseStored("-5"), null);
});

test("the clock writes time and date the way the locale does", () => {
  const now = new Date(2026, 11, 31, 15, 4);
  assert.match(clockText(now, "en-US").time, /3:04\s?PM/);
  assert.match(clockText(now, "de-DE").time, /15:04/);
  assert.match(clockText(now, "en-US").date, /Thu, Dec 31, 2026/);
});
