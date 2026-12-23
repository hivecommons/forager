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

test("a crashed relay check says the display may be stale", () => {
  const reason = JSON.parse(
    '{"RelaySupervisionCrashed":{"action":"The display recovers once a check succeeds; restart Forager if it keeps happening"}}',
  );
  assert.match(
    reasonText(reason),
    /^Checking the relay crashed; the display may be stale\./,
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

test("a relay that stopped by itself says so and how to run it again", () => {
  const stopped = state(
    '{"mode":"NeedsAttention","reason":{"RelayStopped":{"action":"Click Start to run it again"}},"relay":null}',
  );
  assert.deepEqual(relayStatusLines(stopped), ["The relay stopped. Click Start to run it again."]);
});

test("with No new tasks on, the window says so instead of telling the user to wait for work", () => {
  // The service gives every Draining state the NoWork reason.
  const noNewTasks = state(
    '{"mode":"Draining","reason":{"NoWork":{"action":"Wait for work to become available"}},"relay":{"isolation":"podman"}}',
  );
  assert.deepEqual(relayStatusLines(noNewTasks), [
    "Taking no new tasks; the current one will finish.",
    "Tasks run in a podman container.",
  ]);
  // Any other reason is still shown.
  assert.deepEqual(
    relayStatusLines({ ...noNewTasks, reason: { LoginExpired: { which: "github", action: "Sign in to GitHub again from the app" } } }),
    ["GitHub login expired. Sign in to GitHub again from the app.", "Tasks run in a podman container."],
  );
  // Outside Draining, NoWork keeps its own sentence.
  assert.deepEqual(relayStatusLines({ ...noNewTasks, mode: "Idle" }), [
    "No work available from the hive. Wait for work to become available.",
    "Tasks run in a podman container.",
  ]);
});

test("a missing feature is named by what is missing", () => {
  const noRelayControl = state(
    '{"mode":"NeedsAttention","reason":{"FeatureMissing":{"what":"relay_control","action":"Update hivectl to a release with relay control (hivecommons/hive#24535)"}},"relay":null}',
  );
  assert.deepEqual(relayStatusLines(noRelayControl), [
    "This hivectl cannot start or control relays yet. Update hivectl to a release with relay control (hivecommons/hive#24535).",
  ]);
  assert.equal(
    reasonText({
      FeatureMissing: {
        what: "relay_pause",
        action: "Update hivectl to a release with relay pause, or stop the relay instead",
      },
    }),
    "This hivectl cannot pause a running relay yet. Update hivectl to a release with relay pause, or stop the relay instead.",
  );
  // The same sentences as Reason::text in forager-core, one for each `what`.
  const sentences: Record<string, string> = {
    relay_control: "This hivectl cannot start or control relays yet",
    relay_pause: "This hivectl cannot pause a running relay yet",
    paused_state: "Hive cannot hold paused tasks; long pauses will hand back early",
    hand_back: "Hive cannot hand back tasks immediately; will wait for lease expiry",
    login_hold: "Hive does not report expired logins; may not notify promptly",
    quota_hold: "Hive admits tools with unmeasurable quota; Forager will not use them",
    hub_descriptions: "Hub does not provide hive descriptions",
  };
  for (const [what, sentence] of Object.entries(sentences)) {
    assert.equal(reasonText({ FeatureMissing: { what, action: "Read the notes" } }), `${sentence}. Read the notes.`);
  }
  // A `what` this page does not know keeps the general sentence.
  assert.equal(
    reasonText({ FeatureMissing: { what: "something_new", action: "Feature unavailable; some behaviour may differ" } }),
    "Hive is missing an optional feature. Feature unavailable; some behaviour may differ.",
  );
});

test("a relay that could not be started says so and shows what hivectl said", () => {
  const failed = state(
    '{"mode":"NeedsAttention","reason":{"RelayStartFailed":{"action":"Error: no such host"}},"relay":null}',
  );
  assert.deepEqual(relayStatusLines(failed), ["The relay could not be started. Error: no such host."]);
});
