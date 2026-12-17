import assert from "node:assert/strict";
import { test } from "node:test";
import { joinAddress, markJoined, openWorkText, rulesSummary, startBlockedReason } from "./hive-choice.ts";
import type { HubHive, RulesCheck } from "./hive-choice.ts";

const hive = (name: string, extra: Partial<HubHive> = {}): HubHive => ({
  name,
  description: null,
  open_work: 0,
  hub_url: null,
  joined: false,
  ...extra,
});

const accepted: RulesCheck = { can_start: true, why: null, accepted_models: ["opus"], min_effort: "high" };
const refused: RulesCheck = {
  can_start: false,
  why: "This hive accepts only Opus.",
  accepted_models: ["opus"],
  min_effort: "high",
};

test("open work reads as a count", () => {
  assert.equal(openWorkText(0), "No open work right now");
  assert.equal(openWorkText(1), "1 open task");
  assert.equal(openWorkText(14), "14 open tasks");
});

test("joining uses the hive's own hub when the listing gives one", () => {
  assert.equal(joinAddress(hive("bees", { hub_url: "wss://bees/contribute" }), "https://hub"), "wss://bees/contribute");
  assert.equal(joinAddress(hive("bees"), "https://hub"), "https://hub");
});

test("a hive added with hivectl shows as joined", () => {
  const marked = markJoined([hive("bees"), hive("wasps")], [{ name: "Wasps", hub: "h", active: false, disabled: false }]);
  assert.deepEqual(marked.map((h) => h.joined), [false, true]);
});

test("the hive's rules are summarised", () => {
  assert.equal(rulesSummary(accepted), "This hive accepts: opus. Minimum effort: high.");
  assert.equal(
    rulesSummary({ can_start: true, why: null, accepted_models: [], min_effort: null }),
    "This hive accepts: any model. Minimum effort: any.",
  );
});

test("nothing starts before consent, even with an accepted setup", () => {
  const reason = startBlockedReason("bees", { Missing: { fix: "review it" } }, accepted);
  assert.ok(reason?.includes("agree"));
});

test("a refused setup shows why and cannot start", () => {
  assert.equal(startBlockedReason("bees", "Ok", refused), "This hive accepts only Opus.");
});

test("an accepted setup with consent can start", () => {
  assert.equal(startBlockedReason("bees", "Ok", accepted), null);
});

test("without a joined hive nothing can start", () => {
  assert.equal(startBlockedReason(null, "Ok", accepted), "Join a hive first.");
});
