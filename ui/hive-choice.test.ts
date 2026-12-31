import assert from "node:assert/strict";
import { test } from "node:test";
import { refusal } from "./service-error.ts";
import {
  accessNote,
  canJoin,
  chosenHives,
  cleanRole,
  describeHive,
  hiveTitle,
  hubOrigin,
  joinAddress,
  joinFailureText,
  latestOnly,
  markJoined,
  modelOptions,
  modelsNote,
  openWorkText,
  roleSavedText,
  rulesSummary,
  savedToolAction,
  savedToolText,
  startBlockedReason,
  STALE,
} from "./hive-choice.ts";
import type { HubHive, RulesCheck } from "./hive-choice.ts";

const hive = (name: string, extra: Partial<HubHive> = {}): HubHive => ({
  name,
  description: null,
  open_work: 0,
  hub_url: null,
  joined: false,
  ...extra,
});

const accepted: RulesCheck = {
  can_start: true,
  why: null,
  accepted_models: ["opus"],
  min_effort: "high",
};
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
  assert.equal(openWorkText(null), "Open work unknown");
});

test("a hive without a description is described by its organisation", () => {
  assert.equal(
    describeHive(hive("forager", { org: "hivecommons" })),
    "A hive of hivecommons. No description given.",
  );
  assert.equal(describeHive(hive("forager")), "No description given.");
});

test("a hive without a description shows its project name and repository", () => {
  const docling = hive("ibm-docling", {
    title: "IBM docling",
    repository: "docling-project/docling-pipelines",
  });
  assert.equal(describeHive(docling), "IBM docling, docling-project/docling-pipelines");
  assert.equal(
    describeHive(hive("services", { repository: "NerdsWhoFish/services" })),
    "services, NerdsWhoFish/services",
  );
});

test("a description is shown on one line", () => {
  assert.equal(
    describeHive(hive("bees", { description: "Makes\nhoney  daily" })),
    "Makes honey daily",
  );
});

test("a hive is shown under its project name when it has one", () => {
  assert.equal(hiveTitle(hive("ibm-docling", { title: "IBM docling" })), "IBM docling");
  assert.equal(hiveTitle(hive("bees")), "bees");
});

test("an offline hive cannot be joined", () => {
  assert.equal(canJoin(hive("bees", { online: false })), false);
  assert.equal(canJoin(hive("bees", { online: true })), true);
  assert.equal(canJoin(hive("bees")), true);
});

test("a hive that needs access says how to ask for it until it is joined", () => {
  assert.ok(accessNote(hive("bees", { needs_access: true }))?.includes("request access"));
  assert.equal(accessNote(hive("bees", { needs_access: true, joined: true })), null);
  assert.equal(accessNote(hive("bees")), null);
});

test("a join refused for access reads as waiting, not as a failure", () => {
  const waiting = joinFailureText(
    "bees",
    refusal("waiting for bees to approve your request to contribute (ACCESS_PENDING)"),
  );
  assert.ok(waiting.startsWith("Waiting for bees to approve"));
  assert.equal(
    joinFailureText("bees", refusal("hub refused (JOIN_FAILED)")),
    "Could not join bees: hub refused",
  );
});

test("hub addresses compare by origin", () => {
  assert.equal(hubOrigin("wss://Bees.example/contribute"), hubOrigin("https://bees.example/"));
});

test("joining uses the hive's own hub when the listing gives one", () => {
  assert.equal(
    joinAddress(hive("bees", { hub_url: "wss://bees/contribute" }), "https://hub"),
    "wss://bees/contribute",
  );
  assert.equal(joinAddress(hive("bees"), "https://hub"), "https://hub");
});

test("a hive added with hivectl shows as joined", () => {
  const marked = markJoined(
    [hive("bees"), hive("wasps", { hub_url: "https://wasps.example" })],
    [{ name: "Wasps", hub: "wss://wasps.example/contribute", active: false, disabled: false }],
    "https://hub",
  );
  assert.deepEqual(
    marked.map((h) => h.joined),
    [false, true],
  );
});

test("a profile on the same hub under another name counts as joined", () => {
  const marked = markJoined(
    [hive("bluefin", { hub_url: "wss://bluefin.example/contribute" })],
    [
      {
        name: "hosted-bluefin-nmq5",
        hub: "https://bluefin.example",
        active: false,
        disabled: false,
      },
    ],
    "https://hub",
  );
  assert.equal(marked[0].joined, true);
});

test("a profile of the same name on another hub is not this hive", () => {
  const marked = markJoined(
    [hive("wasps", { hub_url: "https://wasps.example" })],
    [{ name: "wasps", hub: "wss://other.example/contribute", active: false, disabled: false }],
    "https://hub",
  );
  assert.equal(marked[0].joined, false);
});

test("the chosen hive is matched to its listing by address, whatever its profile is named", () => {
  // hivectl's profile is named hivecommons; the hub lists that hive as hivecommons-hive.
  const chosen = { hub_url: "wss://hivecommons.example/contribute", hive_name: "hivecommons" };
  const listed = [
    hive("hivecommons-hive", { hub_url: "https://hivecommons.example" }),
    hive("wasps", { hub_url: "wss://wasps.example/contribute" }),
  ];
  assert.deepEqual(chosenHives(listed, chosen, "https://hub"), [true, false]);
  // A listing of the same name at another address is another hive.
  assert.deepEqual(
    chosenHives([hive("hivecommons", { hub_url: "https://other.example" })], chosen, "https://hub"),
    [false],
  );
  // Listings that share one address are told apart by name.
  const shared = [hive("Bees"), hive("wasps")];
  assert.deepEqual(
    chosenHives(shared, { hub_url: "wss://hub/contribute", hive_name: "bees" }, "https://hub"),
    [true, false],
  );
  assert.deepEqual(
    chosenHives(shared, { hub_url: "https://hub", hive_name: "hornets" }, "https://hub"),
    [false, false],
  );
  // A chosen hive with no recorded address is matched by name alone.
  assert.deepEqual(chosenHives(listed, { hub_url: "", hive_name: "wasps" }, "https://hub"), [
    false,
    true,
  ]);
  // No hive is chosen yet.
  assert.deepEqual(chosenHives(listed, null, "https://hub"), [false, false]);
});

test("the hive's rules are summarised", () => {
  assert.equal(rulesSummary(accepted), "This hive accepts: opus. Minimum effort: high.");
});

test("an accepted setup without guidance does not imply unrestricted models or effort", () => {
  assert.equal(
    rulesSummary({ can_start: true, why: null, accepted_models: [], min_effort: null }),
    "This hive accepts this setup.",
  );
});

test("model patterns are described as patterns without inventing an effort floor", () => {
  assert.equal(
    rulesSummary({
      ...refused,
      accepted_models: ["claude-opus-*"],
      accepted_models_are_patterns: true,
      min_effort: null,
    }),
    "This hive accepts: models matching claude-opus-*.",
  );
});

test("a refusal shows only the guidance the hive provided", () => {
  assert.equal(rulesSummary({ ...refused, accepted_models: [] }), "Minimum effort: high.");
  assert.equal(rulesSummary({ ...refused, accepted_models: [], min_effort: null }), "");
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
  // Without a model to choose, only the answer of the hive is waited for.
  assert.match(startBlockedReason("bees", "Ok", null, false, "bob") ?? "", /^Asking the hive/);
});

test("without a joined hive nothing can start", () => {
  assert.equal(startBlockedReason(null, "Ok", accepted), "Join a hive first.");
});

// An answer that arrives only when `release` is called.
function delayed<T>(): {
  promise: Promise<T>;
  release: (value: T) => void;
  fail: (err: unknown) => void;
} {
  let release!: (value: T) => void;
  let fail!: (err: unknown) => void;
  const promise = new Promise<T>((resolve, reject) => {
    release = resolve;
    fail = reject;
  });
  return { promise, release, fail };
}

test("a slow answer for an earlier hub does not replace the current hub's hives", async () => {
  const answers = { a: delayed<HubHive[]>(), b: delayed<HubHive[]>() };
  const listHubHives = latestOnly((hub: "a" | "b") => answers[hub].promise);
  const first = listHubHives("a");
  const second = listHubHives("b");
  answers.b.release([hive("bees")]);
  answers.a.release([hive("wasps")]);
  assert.deepEqual(await second, [hive("bees")]);
  assert.equal(await first, STALE);
});

test("a failure for an earlier hub is dropped, and the current hub's failure is reported", async () => {
  const answers = { a: delayed<HubHive[]>(), b: delayed<HubHive[]>() };
  const listHubHives = latestOnly((hub: "a" | "b") => answers[hub].promise);
  const first = listHubHives("a");
  const second = listHubHives("b");
  answers.a.fail(new Error("hub a is down"));
  answers.b.fail(new Error("hub b is down"));
  assert.equal(await first, STALE);
  await assert.rejects(second, /hub b is down/);
});

test("a typed role is trimmed and lower-cased, and an empty box is no role", () => {
  assert.equal(cleanRole("  Reviewer "), "reviewer");
  assert.equal(cleanRole("scanner"), "scanner");
  assert.equal(cleanRole(""), null);
  assert.equal(cleanRole("   "), null);
});

test("saving a role says what the relay will ask for", () => {
  assert.equal(
    roleSavedText("reviewer", false),
    'The relay will ask the hive for the role "reviewer".',
  );
  assert.equal(roleSavedText(null, false), "No role: the relay takes general work.");
  assert.equal(
    roleSavedText("reviewer", true),
    'The relay will ask the hive for the role "reviewer". The relay running now keeps its role until it is stopped and started again.',
  );
});

const patternAnswer: RulesCheck = {
  can_start: false,
  why: null,
  accepted_models: ["claude-opus-5", "gpt-6-sol"],
  accepted_models_are_patterns: true,
  min_effort: "low",
};
const nameAnswer: RulesCheck = {
  ...patternAnswer,
  accepted_models: ["Claude Opus 5", "claude-opus-7"],
  accepted_models_are_patterns: false,
};

test("the Model list has the accepted models, names Claude Code takes, and what was chosen", () => {
  const offer = { models: ["claude-opus-5-6", "claude-fable-5-2"], all_answered: true };
  // Patterns are not models to pick.
  assert.deepEqual(modelOptions(offer, [patternAnswer, null], []), [
    "claude-opus-5-6",
    "claude-fable-5-2",
  ]);
  // "Claude Opus 5" is a name to read: Claude Code does not take it.
  assert.deepEqual(modelOptions(offer, [nameAnswer, nameAnswer], []), [
    "claude-opus-5-6",
    "claude-fable-5-2",
    "claude-opus-7",
  ]);
  // The saved and the chosen model stay, once each, whatever the hive says.
  assert.deepEqual(modelOptions(offer, [null], ["my-model", "claude-fable-5-2", ""]), [
    "claude-opus-5-6",
    "claude-fable-5-2",
    "my-model",
  ]);
  assert.deepEqual(modelOptions(null, [null], ["my-model"]), ["my-model"]);
});

test("the note about the Model list says when it is not the whole answer", () => {
  const some = { models: ["claude-opus-5-6"], all_answered: true };
  const none = { models: [], all_answered: true };
  assert.match(modelsNote(null, [null]), /^Asking the hive/);
  assert.equal(modelsNote(some, [patternAnswer]), "");
  assert.match(modelsNote({ ...some, all_answered: false }, [patternAnswer]), /did not answer/);
  assert.match(modelsNote({ ...none, all_answered: false }, [patternAnswer]), /did not answer/);
  assert.match(modelsNote(none, [patternAnswer]), /^This hive accepts none of/);
  // A model the hive lists by name is a choice too.
  assert.equal(modelsNote(none, [nameAnswer]), "");
  // Bob has no Model list to say anything about.
  assert.equal(modelsNote(null, [null], "bob"), "");
});

test("the rules line can leave out a hive's patterns and keeps its minimum effort", () => {
  assert.equal(rulesSummary(patternAnswer, false), "Minimum effort: low.");
  assert.equal(
    rulesSummary(nameAnswer, false),
    "This hive accepts: Claude Opus 5, claude-opus-7. Minimum effort: low.",
  );
});

test("several relays for the tool are all named, with the ones that run", () => {
  const saved = { name: "bees", hub: "", active: true, disabled: false, own_tools: ["omp"] };
  const says = (...running: boolean[]) => {
    const relays = running.map((each, index) => ({ name: "abc"[index], running: each }));
    return savedToolText(saved, "claude", relays)!.split("cannot run Claude Code. ")[1];
  };
  const onward = " Or choose Oh My Pi above.";
  assert.equal(says(false, false), `Your relays a and b can: start one on Your relays.${onward}`);
  assert.equal(says(false, true), `Your relays a and b can, and b is running.${onward}`);
  assert.equal(says(true, true), `Your relays a and b can, and they are running.${onward}`);
  assert.equal(
    says(true, true, false),
    `Your relays a, b and c can, and a and b are running.${onward}`,
  );
});

test("with a hivectl that can change it, the saved tool is named and the buttons are the way on", () => {
  const saved = { name: "bees", hub: "", active: true, disabled: false, own_tools: ["omp"] };
  assert.equal(
    savedToolText(saved, "claude", [], true),
    "Oh My Pi is saved for this hive, so its relay cannot run Claude Code yet.",
  );
  assert.equal(
    savedToolText(saved, "claude", [{ name: "docs", running: true }], true),
    "Oh My Pi is saved for this hive, so its relay cannot run Claude Code yet. Your relay docs can, and it is running.",
  );
  assert.equal(savedToolText(saved, "omp", [], true), null);
});

test("the button names the tool as a kind of relay", () => {
  assert.equal(savedToolAction("codex", []), "Add a Codex relay");
  assert.equal(savedToolAction("openrouter", []), "Add an OpenRouter relay");
  assert.equal(savedToolAction("llm-d", []), "Add an llm-d relay");
});
