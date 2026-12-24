import assert from "node:assert/strict";
import { test } from "node:test";
import { signInCommand } from "./ai-tool.ts";
import { reasonText } from "./relay-status.ts";

test("the sign-in command opens the hive's relay in its own runtime", () => {
  assert.equal(
    signInCommand("Bees", "podman"),
    "podman exec -it hive-contributor-bees tmux attach -t contributor",
  );
  assert.match(signInCommand("bees", "docker"), /^docker exec /);
  // krun is a runtime of Podman's.
  assert.match(signInCommand("bees", "krun"), /^podman exec /);
});

test("a relay that waits for agy's sign-in says so", () => {
  const reason = { AgySignInNeeded: { action: "Sign in to Google in a terminal" } };
  assert.equal(
    reasonText(reason),
    "Waiting for agy to be signed in. Sign in to Google in a terminal.",
  );
});
