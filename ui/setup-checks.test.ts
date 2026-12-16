import assert from "node:assert/strict";
import { test } from "node:test";
import { failingChecks, fixHint } from "./setup-checks.ts";
import type { SetupChecks } from "./setup-checks.ts";

// The JSON the app sends for SetupChecks.
const allOk = (): SetupChecks =>
  JSON.parse(
    '{"container_runtime":"Ok","hivectl":"Ok","github_signin":"Ok","claude_signin":"Ok","consent":"Ok"}',
  );

test("nothing is failing when every check is Ok", () => {
  assert.deepEqual(failingChecks(allOk()), []);
});

for (const name of ["container_runtime", "hivectl", "github_signin", "claude_signin"] as const) {
  test(`${name} is named with its fix when missing`, () => {
    const checks = { ...allOk(), [name]: { Missing: { fix: "do this" } } };
    assert.deepEqual(failingChecks(checks), [name]);
    assert.equal(fixHint(checks[name]), "do this");
  });
}

test("consent does not block the first-run screen", () => {
  const checks = { ...allOk(), consent: { Missing: { fix: "review it" } } };
  assert.deepEqual(failingChecks(checks), []);
});
