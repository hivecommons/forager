import assert from "node:assert/strict";
import { test } from "node:test";
import { relayStatusLines } from "./relay-status.ts";
import { relayCards } from "./relay-cards-model.ts";
import type { CardsState } from "./relay-cards-model.ts";
import { hasTask } from "./relays-model.ts";
import { allRows } from "./several-relays.ts";
import type { AllState } from "./several-relays.ts";
import {
  announcement,
  sidebarKind,
  sidebarLabel,
  taskRunning,
  whyLine,
} from "./simple-view-model.ts";

// What the pages say while a relay repairs a pull request of the contributor or
// looks at the open ones for comments.

const fix = { kind: "Repair", repository: "org/app", issue_or_pr: "#14", elapsed_seconds: 360 };
const look = { kind: "Review", repository: "", issue_or_pr: "", elapsed_seconds: 60 };
const task = { repository: "org/app", issue_or_pr: "#12", elapsed_seconds: 1080 };
const noWork = { NoWork: { action: "Wait for work to become available" } };

/// The hive's own relay, bees, with `beside` and what `more` says.
const state = (beside: object[], more: object = {}): AllState =>
  ({
    mode: "Working",
    reason: null,
    hive: { hive_name: "bees" },
    relay: { status: "ready", isolation: "podman", beside },
    task: null,
    quota: null,
    setup: { consent: "Ok" },
    ...more,
  }) as never;

/// The same with the relay docs beside it, which does `beside`.
const withDocs = (own: AllState, beside: object[], more: object = {}): AllState =>
  ({
    ...own,
    relays: [
      { ...own, name: "bees" },
      { ...state(beside, more), name: "docs" },
    ],
  }) as never;

test("the list of all relays says what each does beside its task, and for how long", () => {
  const both = withDocs(state([fix]), [fix, look], { task });
  const [bees, docs] = allRows(both, 60) as unknown as {
    beside: { words: string; name: string; link: object | null; time: string }[];
    busy: boolean;
    note: string;
  }[];
  assert.deepEqual(bees.beside, [
    {
      words: "Repairing your pull request",
      name: "org/app · #14",
      link: {
        repository: "org/app",
        number: "14",
        address: "https://github.com/org/app/issues/14",
      },
      time: "Running for 7 min",
    },
  ]);
  assert.equal(bees.busy, true, "a stop has to ask what becomes of it");
  assert.equal(bees.note, "Running for 7 min");
  assert.deepEqual(
    docs.beside.map((each) => each.words),
    ["Also repairing your pull request", "Also checking your open pull requests for comments"],
  );
  assert.equal(docs.beside[1].name, "");
});

test("a repair that goes on after No new tasks, a pause or a stop is still one", () => {
  for (const mode of ["Draining", "Paused"]) {
    const rows = allRows(withDocs(state([fix], { mode }), []));
    const { beside } = rows[0] as unknown as { beside: { words: string }[] };
    assert.equal(beside[0].words, "Still repairing your pull request");
  }
  const drained = { mode: "Draining", reason: noWork };
  assert.equal(whyLine(state([fix], drained)), "Taking no new tasks.");
  assert.equal(relayStatusLines(state([fix], drained))[0], "Taking no new tasks.");
  const finishes = "Taking no new tasks; the current one will finish.";
  assert.equal(whyLine(state([fix], { ...drained, task })), finishes);
  assert.equal(whyLine(state([], drained)), finishes);
});

test("the sidebar counts a relay that only repairs, and a quit asks about it", () => {
  const drained = state([fix], { mode: "Draining" });
  assert.equal(
    sidebarKind(withDocs(state([], { mode: "Idle" }), [fix], { mode: "Draining" }), false),
    "working",
  );
  assert.equal(sidebarLabel(withDocs(drained, [], { mode: "Idle" })), "1 of 2 working");
  assert.equal(taskRunning(drained), true);
  assert.equal(taskRunning(withDocs(state([]), [look])), true);
  assert.equal(taskRunning(withDocs(state([]), [])), false);
});

test("Your relays and Choose a hive name the pull request", () => {
  const docs = withDocs(state([]), [fix]);
  assert.equal(hasTask(docs, "docs"), true);
  // The card of the relay names the repair, with where it is on GitHub.
  const [, card] = relayCards(docs as unknown as CardsState, []);
  assert.deepEqual(
    card.beside.map((line) => [line.words, line.name]),
    [["Repairing your pull request", "org/app · #14"]],
  );
  const looks = relayCards(withDocs(state([]), [look]) as unknown as CardsState, [])[1];
  assert.deepEqual(
    looks.beside.map((line) => line.words),
    ["Checking your open pull requests for comments"],
  );
  assert.equal(relayStatusLines(state([fix]))[0], "Repairing your pull request org/app #14.");
  assert.equal(relayStatusLines(state([fix], { task }))[0], "Working on a task.");
});

test("a screen reader hears that a repair begins and ends, not that it goes on", () => {
  const later = { ...fix, elapsed_seconds: 420 };
  const works = state([], { task });
  const heard = "Forager: Working. org/app #12. Also repairing your pull request org/app · #14.";
  assert.equal(announcement(works, state([fix], { task })), heard);
  assert.equal(announcement(state([fix], { task }), state([later], { task })), null);
  assert.equal(announcement(state([fix], { task }), works), "Forager: Working. org/app #12.");
});
