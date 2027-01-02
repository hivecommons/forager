import assert from "node:assert/strict";
import test from "node:test";
import { untilNewDay } from "./new-day.ts";

// The times are local, as the words that name a day are.

test("how long until the day changes", () => {
  const at = (hour: number, minute: number) => new Date(2026, 11, 24, hour, minute);
  const minutes = (count: number) => count * 60 * 1000;
  assert.equal(untilNewDay(at(14, 10)), minutes(9 * 60 + 50));
  assert.equal(untilNewDay(at(0, 0)), minutes(24 * 60));
  assert.equal(untilNewDay(at(23, 59)), minutes(1));
  // The next day is the one after the month's, and the year's.
  assert.equal(untilNewDay(new Date(2026, 11, 31, 23, 59)), minutes(1));
  assert.equal(untilNewDay(new Date(2026, 11, 31, 0, 0)), minutes(24 * 60));
});
