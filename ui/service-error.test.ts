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

test("the refusal suffix follows the Rust code grammar", () => {
  for (const code of ["example", "CODE_2", "code_2"]) {
    const refused = refusal(`Failed (during setup) (${code})`);
    assert.equal(errorCode(refused), code);
    assert.equal(String(refused), "Failed (during setup)");
  }

  for (const text of [
    "failed (Os_Error)",
    "failed ()",
    "failed (2code)",
    "failed (_code)",
    "failed (café)",
    "failed (parse_error)\n",
    "(START_IN_PROGRESS)",
    "code in the middle (parse_error) more",
  ]) {
    const own = refusal(text);
    assert.equal(errorCode(own), null);
    assert.equal(String(own), text);
  }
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
