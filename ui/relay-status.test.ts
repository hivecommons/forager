import assert from "node:assert/strict";
import { test } from "node:test";
import { reasonText, relayLine, relayRows, relayStatusLines, roleLine } from "./relay-status.ts";
import type { Reason, RelayState, RelaySummary } from "./relay-status.ts";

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
  const reason = JSON.parse(
    '{"QuotaUnmeasurable":{"action":"Use an AI tool with measurable quota, or check your subscription"}}',
  );
  assert.match(reasonText(reason), /^Cannot measure quota; not starting work\./);
});

test("an expired login names which one", () => {
  assert.match(
    reasonText({
      LoginExpired: { which: "github", action: "Sign in to GitHub again from the app" },
    }),
    /^GitHub login expired/,
  );
});

test("an unreadable relay status says the display may be stale", () => {
  const reason = JSON.parse(
    '{"RelayStatusUnreadable":{"action":"Check that hivectl and the hive are reachable; the display recovers once the status can be read"}}',
  );
  assert.match(reasonText(reason), /^Cannot read the relay's status; the display may be stale\./);
});

test("a crashed relay check says the display may be stale", () => {
  const reason = JSON.parse(
    '{"RelaySupervisionCrashed":{"action":"The display recovers once a check succeeds; restart Forager if it keeps happening"}}',
  );
  assert.match(reasonText(reason), /^Checking the relay crashed; the display may be stale\./);
});

test("a long pause handed back says why nothing runs and how to go on", () => {
  const handedBack = state(
    '{"mode":"Idle","reason":{"HandedBack":{"action":"Click Start to take a new task"}},"relay":null}',
  );
  assert.deepEqual(relayStatusLines(handedBack), [
    "Paused too long; the task was handed back to the hive. Click Start to take a new task.",
  ]);
});

test("a stopped relay is said to be stopped, not to be waiting for work", () => {
  // The state the service sends after a quit: it keeps the NoWork reason.
  const afterQuit = state(
    '{"mode":"Idle","reason":{"NoWork":{"action":"Wait for work to become available"}},"relay":{"hive_name":"example-hive","status":"stopped","isolation":"podman","version":"6.0.0"}}',
  );
  assert.equal(
    relayStatusLines(afterQuit)[0],
    "Not contributing; the relay is stopped. To contribute again, choose Start.",
  );
  // A relay that runs and has nothing to do is waiting for work.
  const waiting = state(
    '{"mode":"Idle","reason":{"NoWork":{"action":"Wait for work to become available"}},"relay":{"hive_name":"example-hive","status":"ready","isolation":"podman","version":"6.0.0"}}',
  );
  assert.equal(
    relayStatusLines(waiting)[0],
    "No work available from the hive. Wait for work to become available.",
  );
  // A stopped relay with another reason keeps that reason's sentence.
  const handedBack = state(
    '{"mode":"Idle","reason":{"HandedBack":{"action":"Click Start to take a new task"}},"relay":{"hive_name":"example-hive","status":"stopped","isolation":"podman","version":"6.0.0"}}',
  );
  assert.equal(
    relayStatusLines(handedBack)[0],
    "Paused too long; the task was handed back to the hive. Click Start to take a new task.",
  );
});

test("a newer release is announced", () => {
  const lines = relayStatusLines(
    state('{"mode":"Working","reason":null,"relay":null,"update_available":"0.2.0"}'),
  );
  assert.deepEqual(lines, [
    "Working on a task.",
    "Forager 0.2.0 is available. Update it from your package source.",
  ]);
});

test("a relay that stopped by itself says so and how to run it again", () => {
  const stopped = state(
    '{"mode":"NeedsAttention","reason":{"RelayStopped":{"action":"Click Start to run it again"}},"relay":null}',
  );
  assert.deepEqual(relayStatusLines(stopped), ["The relay stopped. Click Start to run it again."]);
});

test("a withdrawn release is announced with the version to install instead", () => {
  const lines = relayStatusLines(
    state(
      '{"mode":"Working","reason":null,"relay":null,"known_bad":{"version":"0.2.1","install":"0.2.0"}}',
    ),
  );
  assert.deepEqual(lines, [
    "Working on a task.",
    "Forager 0.2.1 has a known problem; install 0.2.0 from your package source instead.",
  ]);
});

test("a withdrawn release is said before the newer-release line", () => {
  const lines = relayStatusLines(
    state(
      '{"mode":"Working","reason":null,"relay":null,"known_bad":{"version":"0.2.1","install":"0.2.0"},"update_available":"0.2.2"}',
    ),
  );
  assert.deepEqual(lines, [
    "Working on a task.",
    "Forager 0.2.1 has a known problem; install 0.2.0 from your package source instead.",
    "Forager 0.2.2 is available. Update it from your package source.",
  ]);
});

test("a relay in the list that finishes its last task is not said to have no work", () => {
  const row = (mode: RelaySummary["mode"], reason: Reason) =>
    relayLine({ name: "docs", mode, relay: null, task: null, reason, quota: null });
  const noWork = { NoWork: { action: "Wait for work to become available" } };
  assert.equal(row("Draining", noWork), "Finishing the current task");
  assert.match(row("Idle", noWork), /^Idle — No work available from the hive\./);
  const paused = { Paused: { action: "Click Resume to continue" } };
  assert.match(row("Draining", paused), / — Paused by you\./);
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
    relayStatusLines({
      ...noNewTasks,
      reason: { LoginExpired: { which: "github", action: "Sign in to GitHub again from the app" } },
    }),
    [
      "GitHub login expired. Sign in to GitHub again from the app.",
      "Tasks run in a podman container.",
    ],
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
    assert.equal(
      reasonText({ FeatureMissing: { what, action: "Read the notes" } }),
      `${sentence}. Read the notes.`,
    );
  }
  // A `what` this page does not know keeps the general sentence.
  assert.equal(
    reasonText({
      FeatureMissing: {
        what: "something_new",
        action: "Feature unavailable; some behaviour may differ",
      },
    }),
    "Hive is missing an optional feature. Feature unavailable; some behaviour may differ.",
  );
});

test("a relay that could not be started says so and shows what hivectl said", () => {
  const failed = state(
    '{"mode":"NeedsAttention","reason":{"RelayStartFailed":{"action":"Error: no such host"}},"relay":null}',
  );
  assert.deepEqual(relayStatusLines(failed), [
    "The relay could not be started. Error: no such host.",
  ]);
});

test("a relay without a role says nothing about roles", () => {
  const plain = state('{"mode":"Working","reason":null,"relay":{"isolation":"podman"}}');
  assert.equal(roleLine(plain), null);
  assert.deepEqual(relayStatusLines(plain), [
    "Working on a task.",
    "Tasks run in a podman container.",
  ]);
  assert.equal(roleLine(state('{"mode":"Idle","reason":null,"relay":null}')), null);
});

test("a relay that asked for a role shows which", () => {
  const reviewer = state(
    '{"mode":"Working","reason":null,"relay":{"isolation":"podman","role":"reviewer"},"relay_role":"reviewer"}',
  );
  assert.deepEqual(relayStatusLines(reviewer), [
    "Working on a task.",
    "Tasks run in a podman container.",
    'This relay asked the hive for the role "reviewer".',
  ]);
});

test("a role chosen before the relay starts is named as the one it will ask for", () => {
  const waiting = state('{"mode":"Idle","reason":null,"relay":null,"relay_role":"scanner"}');
  assert.equal(
    roleLine(waiting),
    'The relay will ask the hive for the role "scanner" when it starts.',
  );
});

test("a role changed while the relay runs applies from the next start", () => {
  const changed = state(
    '{"mode":"Working","reason":null,"relay":{"isolation":"podman","role":"scanner"},"relay_role":"reviewer"}',
  );
  assert.equal(
    roleLine(changed),
    'This relay asked the hive for the role "scanner". The next start asks for "reviewer".',
  );
  const cleared = state(
    '{"mode":"Working","reason":null,"relay":{"isolation":"podman","role":"scanner"}}',
  );
  assert.equal(
    roleLine(cleared),
    'This relay asked the hive for the role "scanner". The next start asks for no role.',
  );
  const added = state(
    '{"mode":"Working","reason":null,"relay":{"isolation":"podman"},"relay_role":"reviewer"}',
  );
  assert.equal(
    roleLine(added),
    'This relay asked the hive for no role. The next start asks for "reviewer".',
  );
});

test("a refused role says why and what to ask the hive's owner for", () => {
  const refused = state(
    `{"mode":"NeedsAttention","reason":{"RoleRefused":{"role":"reviewer","action":"This hive allows the role \\"reviewer\\", but your GitHub login has no grant for it. Ask the hive's owner to grant \\"reviewer\\" to your login, or clear the role to take general work"}},"relay":null,"relay_role":"reviewer"}`,
  );
  assert.equal(
    relayStatusLines(refused)[0],
    'The hive refused this relay\'s agent role. This hive allows the role "reviewer", but your GitHub login has no grant for it. Ask the hive\'s owner to grant "reviewer" to your login, or clear the role to take general work.',
  );
});

test("update checks that keep failing are said in one line", () => {
  const lines = relayStatusLines(
    state('{"mode":"Working","reason":null,"relay":null,"update_check_failing":true}'),
  );
  assert.deepEqual(lines, [
    "Working on a task.",
    "Cannot check for Forager updates. Look for a newer version at your package source.",
  ]);
});

test("failing update checks beside a release already shown name the package source once", () => {
  const lines = relayStatusLines(
    state(
      '{"mode":"Working","reason":null,"relay":null,"update_available":"0.2.0","update_check_failing":true}',
    ),
  );
  assert.deepEqual(lines, [
    "Working on a task.",
    "Forager 0.2.0 is available. Update it from your package source.",
    "Cannot check for Forager updates.",
  ]);
});

test("update checks that work, or a service that does not report them, add no line", () => {
  assert.deepEqual(
    relayStatusLines(
      state('{"mode":"Working","reason":null,"relay":null,"update_check_failing":false}'),
    ),
    ["Working on a task."],
  );
  assert.deepEqual(relayStatusLines(state('{"mode":"Working","reason":null,"relay":null}')), [
    "Working on a task.",
  ]);
});

test("failing update checks say since when the last one got an answer", () => {
  // Midnight UTC, 21 December 2026, as the service records it.
  const answeredAt = Date.UTC(2026, 11, 21) / 1000;
  const failing = state(
    `{"mode":"Working","reason":null,"relay":null,"update_check_failing":true,"update_check_last_ok":${answeredAt}}`,
  );
  assert.deepEqual(relayStatusLines(failing), [
    "Working on a task.",
    "Cannot check for Forager updates since 2026-12-21. Look for a newer version at your package source.",
  ]);
  // With a release already shown, the line stays short.
  const beside = state(
    `{"mode":"Working","reason":null,"relay":null,"update_available":"0.2.0","update_check_failing":true,"update_check_last_ok":${answeredAt}}`,
  );
  assert.deepEqual(relayStatusLines(beside), [
    "Working on a task.",
    "Forager 0.2.0 is available. Update it from your package source.",
    "Cannot check for Forager updates since 2026-12-21.",
  ]);
});

test("a restart that paused lending says so and how to resume", () => {
  const paused = state(
    '{"mode":"NeedsAttention","reason":{"LendingPausedAfterRestart":{"action":"Click Start to resume lending"}},"relay":null}',
  );
  assert.deepEqual(relayStatusLines(paused), [
    "Lending is paused after a restart. Click Start to resume lending.",
  ]);
});

test("one row per named relay beside the hive's own, each with role and task", () => {
  const two = JSON.parse(`{
    "mode": "Working",
    "reason": null,
    "relay": { "isolation": "podman" },
    "hive": { "hive_name": "bees" },
    "relays": [
      { "name": "bees", "mode": "Working", "relay": { "isolation": "podman" },
        "task": { "repository": "owner/repo", "issue_or_pr": "#1", "elapsed_seconds": 10, "progress": null },
        "reason": null, "quota": null, "role": "reviewer" },
      { "name": "bees-scan", "mode": "Working", "relay": null,
        "task": { "repository": "other/repo", "issue_or_pr": "#2", "elapsed_seconds": 5, "progress": null },
        "reason": null, "quota": null, "role": "scanner" },
      { "name": "bees-ci", "mode": "Paused", "relay": null, "task": null,
        "reason": { "Paused": { "action": "" } }, "quota": null }
    ]
  }`);
  assert.deepEqual(relayRows(two), [
    "bees-scan: Working (role: scanner) — other/repo #2",
    "bees-ci: Paused — Paused by you.",
  ]);
  // A state without the list, as an older service sends, has no rows.
  assert.deepEqual(relayRows({ mode: "Idle", reason: null, relay: null }), []);
});

test("a stop that waits for its task is told apart from no new tasks", () => {
  const state: RelayState = {
    mode: "Draining",
    reason: { NoWork: { action: "Wait for work to become available" } },
    relay: null,
  };
  assert.deepEqual(relayStatusLines(state), ["Taking no new tasks; the current one will finish."]);
  assert.deepEqual(relayStatusLines({ ...state, after_task: "Stop" }), [
    "Forager stops contributing when the current task is done.",
  ]);
});
