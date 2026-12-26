import assert from "node:assert/strict";
import { test } from "node:test";
import { limitOptions, limitsSavedText, limitText, memoryRoomText } from "./limits.ts";

const laptop = { memory_gb: 8, free_memory_gb: 5, cpus: 4 };

test("limits: only what this computer can give is offered, and what is in use", () => {
  assert.deepEqual(limitOptions("memory_gb", laptop, []), [4, 5, 6, 7, 8]);
  assert.deepEqual(limitOptions("cpus", laptop, [12]), [1, 2, 3, 4, 12]);
  assert.equal(limitOptions("memory_gb", null, []).at(-1), 64);
});

test("limits: the texts say the unit, the hive and what a running relay does", () => {
  assert.equal(limitText("memory_gb", 6), "6 GB");
  assert.equal(limitText("cpus", 3), "3");
  assert.equal(memoryRoomText(laptop), "This computer has room for 5 GB.");
  assert.equal(memoryRoomText(null), "");
  assert.equal(limitsSavedText("bees", false), "Saved for bees. Used from the next start.");
  assert.match(limitsSavedText(null, true), /^Saved as the default\..* keeps its limits until/);
});
