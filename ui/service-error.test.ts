import assert from "node:assert/strict";
import { test } from "node:test";
import { errorCode, errorText, refusal } from "./service-error.ts";

test("a refusal keeps the service's code beside its words", () => {
  const refused = refusal("The start was cancelled. (START_CANCELLED)");
  assert.equal(String(refused), "The start was cancelled.");
  assert.equal(`${refused}`, "The start was cancelled.");
  assert.equal(errorCode(refused), "START_CANCELLED");
});

test("a refusal in lower-case words keeps its code too", () => {
  assert.equal(errorCode(refusal("No answer (command_failed)")), "command_failed");
});

test("the codes the window tells apart are codes here too", () => {
  // The same cases crates/forager-core/src/service/client.rs tests for
  // `refusal_code`, so the two parsers cannot drift apart.
  assert.equal(
    errorCode(refusal("Forager is still starting up. Try again in a moment. (START_IN_PROGRESS)")),
    "START_IN_PROGRESS",
  );
  assert.equal(
    errorCode(refusal("Failed to parse command: unknown command Exit (parse_error)")),
    "parse_error",
  );
  // One lower-case word alone is not a code, on this side or that one.
  assert.equal(errorCode(refusal("The relay ended (unknown)")), null);
  assert.equal(errorCode(refusal("The relay ended (NotACode)")), null);
});

test("an error without the service's code carries none", () => {
  const own = refusal("Could not run the command (os error 2)");
  assert.equal(String(own), "Could not run the command (os error 2)");
  assert.equal(errorCode(own), null);
  assert.equal(errorCode("The start was cancelled."), null);
});

test("the words of an error are for the page, or there are none", () => {
  assert.equal(
    errorText(refusal("The start was cancelled. (START_CANCELLED)")),
    "The start was cancelled.",
  );
  assert.equal(errorText("Forager's own words"), "Forager's own words");
  assert.equal(errorText(new TypeError("not for the page")), null);
});
