import assert from "node:assert/strict";
import { test } from "node:test";
import { errorCode, errorText, serviceError } from "./service-error.ts";

test("a refusal keeps its words for a page that shows them, and its code beside", () => {
  const error = serviceError("The relay could not be stopped (RELAY_STOP_FAILED)");
  assert.equal(errorText(error), "The relay could not be stopped");
  assert.equal(errorCode(error), "RELAY_STOP_FAILED");
});

test("a page that shows an error keeps its fallback for one without words", () => {
  // `invoke` hands a page a ServiceError where it handed a string before, so
  // a page that gated its display on the error being a string must still be
  // shown the refusal's words, and still say its own words for anything else.
  assert.equal(errorText(new Error("the network went away")), null);
  assert.equal(errorText(undefined), null);
});

test("a plain string keeps its words, as before", () => {
  assert.equal(errorText("Not running"), "Not running");
});
