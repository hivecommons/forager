import assert from "node:assert/strict";
import test from "node:test";
import { canKeep, viewOf, whyRelay } from "./several-relays.ts";
import type { AllState } from "./several-relays.ts";

const relay = { hive_name: "bees", status: "working", isolation: "podman", version: "6" };
const task = { repository: "org/app", issue_or_pr: "#5", elapsed_seconds: 600, progress: null };
const noWork = { NoWork: { action: "Wait for work to become available" } };
const row = (name: string) => ({ name, mode: "Working", relay, task, reason: null, quota: null });
const own = row("bees");
const docs = row("docs");
const state = {
  ...own,
  hive: { hub_url: "https://hub.example", hive_name: "bees" },
  after_task: "Stop",
} as unknown as AllState;

test("a copy that goes because fewer were chosen cannot be kept", () => {
  const copy = { ...row("docs.3"), mode: "Draining", reason: noWork, after_task: "Stop" };
  const three = { ...state, relays: [own, docs, copy] } as unknown as AllState;
  const why = (all: AllState) => whyRelay(viewOf(all, "docs.3", []));
  const fewer = { ...three, relay_copies: { docs: 2 } };
  assert.equal(
    why(fewer),
    "This relay stops when its task is done, because you chose fewer copies.",
  );
  assert.equal(canKeep(fewer), false);
  const same = { ...three, relay_copies: { docs: 3 } };
  assert.match(why(same), /choose Keep contributing\.$/);
  assert.equal(canKeep(same), true);
  assert.equal(
    canKeep({ ...fewer, relays: [{ ...own, after_task: "Stop" }, copy] } as AllState),
    true,
  );
  const quits = {
    ...fewer,
    relays: [own, docs, { ...copy, after_task: "Quit" }],
  } as unknown as AllState;
  assert.doesNotMatch(why({ ...quits, after_task: "Quit" }), /Keep contributing/);
});

test("the relay of a hive whose name ends as a copy's does is not one too many", () => {
  const hive = { ...state.hive!, hive_name: "hive-v1.2" };
  const waits = { ...own, name: "hive-v1.2", after_task: "Stop" };
  const dotted = { ...state, hive, after_task: "Stop", relays: [waits] } as AllState;
  assert.equal(canKeep(dotted), true);
  assert.match(whyRelay(viewOf(dotted, "hive-v1.2", [])), /choose Keep contributing\.$/);
});
