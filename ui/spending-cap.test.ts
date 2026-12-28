import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { reasonText } from "./relay-status.ts";

test("a relay that reached its monthly spending cap says so, as the service does", () => {
  const file = new URL("../crates/forager-core/src/reason.rs", import.meta.url);
  const text = /SpendingCapReached \{ \.\. \} => "(.* .*)"/.exec(readFileSync(file, "utf8"))?.[1];
  assert.ok(text, "the service has no words for it");
  const reason = JSON.parse('{"SpendingCapReached":{"action":"Raise the cap"}}');
  assert.equal(reasonText(reason), `${text}. Raise the cap.`);
});
