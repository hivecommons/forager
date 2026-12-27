import assert from "node:assert/strict";
import { test } from "node:test";
import { noList } from "./activity-model.ts";
import type { Activity } from "./activity-model.ts";
import * as choice from "./hive-choice.ts";

// Read through a cast, so the test also runs where these do not exist yet.
type Blocked = (hive: string, consent: "Ok", check: object | null, http: boolean) => string | null;
const { startBlockedReason, foundNotes } = choice as unknown as {
  startBlockedReason: Blocked;
  foundNotes(found: object, listed: boolean | null): string[];
};

test("Start waits for the box of an unencrypted connection", () => {
  const check = { can_start: true, why: null, accepted_models: [], min_effort: null };
  const waits = "Tick the box above to accept the unencrypted connection first.";
  assert.equal(startBlockedReason("home", "Ok", check, true), waits);
  assert.equal(startBlockedReason("home", "Ok", check, false), null);
});

test("what is said about a hive found by its address", () => {
  const found = { name: "home-2", name_taken: "home" };
  const [unlisted, renamed, ...rest] = foundNotes(found, false);
  assert.match(unlisted, /not listed on the hub.*only if you know who runs it/);
  assert.match(renamed, /already have a hive named home at another address.*named home-2/);
  assert.deepEqual(rest, []);
  assert.deepEqual(foundNotes({ name: "home", name_taken: null }, true), []);
  // The hub's list could not be read: nothing says that the hive is listed.
  assert.equal(foundNotes({ name: "home", name_taken: null }, null).length, 1);
});

test("Activity says why nothing was asked over an unencrypted connection", () => {
  const activity = { state: "http_not_accepted", hive: "home" } as unknown as Activity;
  const message = noList(activity, 7, "work", "");
  assert.match(message?.title ?? "", /not encrypted.*not sent it your GitHub name/);
  assert.equal(message?.link?.href, "choose-hive.html");
});
