import assert from "node:assert/strict";
import { test } from "node:test";
import { reasonText, relayStatusLines } from "./relay-status.ts";
import type { RelayState } from "./relay-status.ts";

// State as the service serializes it.
const state = (json: string): RelayState => JSON.parse(json);

test("at the reserve the window says quota reserve reached", () => {
  const held = state(
    '{"mode":"Idle","reason":{"QuotaReserveReached":{"action":"Work will resume after your quota resets"}},"relay":{"isolation":"podman"}}',
  );
  assert.deepEqual(relayStatusLines(held), [
    "Quota reserve reached; waiting for reset. Work will resume after your quota resets.",
    "Tasks run in a podman container.",
  ]);
});

test("an unreadable quota says why no task starts", () => {
  const reason = JSON.parse('{"QuotaUnmeasurable":{"action":"Use an AI tool with measurable quota, or check your subscription"}}');
  assert.match(reasonText(reason), /^Cannot measure quota; not starting work\./);
});

test("an expired login names which one", () => {
  assert.match(reasonText({ LoginExpired: { which: "github", action: "Sign in to GitHub again from the app" } }), /^GitHub login expired/);
});

test("an unreadable relay status says the display may be stale", () => {
  const reason = JSON.parse(
    '{"RelayStatusUnreadable":{"action":"Check that hivectl and the hive are reachable; the display recovers once the status can be read"}}',
  );
  assert.match(
    reasonText(reason),
    /^Cannot read the relay's status; the display may be stale\./,
  );
});

test("a long pause handed back says why nothing runs and how to go on", () => {
  const handedBack = state('{"mode":"Idle","reason":{"HandedBack":{"action":"Click Start to take a new task"}},"relay":null}');
  assert.deepEqual(relayStatusLines(handedBack), [
    "Paused too long; the task was handed back to the hive. Click Start to take a new task.",
  ]);
});

test("a newer release is announced", () => {
  const lines = relayStatusLines(state('{"mode":"Working","reason":null,"relay":null,"update_available":"0.2.0"}'));
  assert.deepEqual(lines, ["Working on a task.", "Forager 0.2.0 is available. Update it from your package source."]);
});

test("a withdrawn version says to install the latest release", () => {
  const lines = relayStatusLines(state('{"mode":"Idle","reason":null,"relay":null,"version_withdrawn":true}'));
  assert.deepEqual(lines, ["This Forager version has a known problem; install the latest release instead."]);
});

test("a withdrawn version with a newer release names both", () => {
  const lines = relayStatusLines(
    state('{"mode":"Working","reason":null,"relay":null,"version_withdrawn":true,"update_available":"0.1.1"}'),
  );
  assert.deepEqual(lines, [
    "Working on a task.",
    "This Forager version has a known problem; install the latest release instead.",
    "Forager 0.1.1 is available. Update it from your package source.",
  ]);
});
