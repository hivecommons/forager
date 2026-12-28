import assert from "node:assert/strict";
import { test } from "node:test";
import { otherAccess } from "./other-access.ts";

const hive = (name: string, relay_tools: Record<string, string> = {}) => ({
  name,
  hub: `https://${name}.example`,
  active: name === "bees",
  disabled: false,
  relays: Object.keys(relay_tools),
  relay_tools,
});
const claude = { tool: "claude", tool_keys: { bob: ["BOB_API_KEY"] } };
const unused = { tool: "bob", uses: "No relay uses this now." };

test("each tool of an added relay is listed with the relays it is for", () => {
  const relays = { docs: "vllm", scan: "openrouter", review: "vllm", fix: "codex", tidy: "vllm" };
  assert.deepEqual(otherAccess(claude, [hive("bees", relays)], "", []), [
    { tool: "vllm", uses: "For the relays docs, review and tidy of the hive bees." },
    { tool: "openrouter", uses: "For the relay scan of the hive bees." },
    unused,
  ]);
});

test("hivectl has one name for four tools: Forager's own record says which it is", () => {
  const state = { tool: "claude", relay_tools: { docs: "llm-d" } };
  assert.deepEqual(otherAccess(state, [hive("bees", { Docs: "openrouter" })], "", []), [
    { tool: "llm-d", uses: "For the relay Docs of the hive bees." },
  ]);
});

test("a tool that has its rows already has no second ones", () => {
  const state = { ...claude, tool: "bob", hive_tool: "vllm", hive_tools: { bees: "vllm" } };
  const relays = { docs: "vllm", scan: "bob" };
  assert.deepEqual(otherAccess(state, [hive("bees", relays)], "vllm", []), []);
});

test("a key of a hive that is not chosen now is not one that nothing uses", () => {
  const state = { ...claude, hive_tools: { wasps: "bob", gone: "openrouter" } };
  assert.deepEqual(otherAccess(state, [hive("bees", { scan: "bob" }), hive("wasps")], "", []), [
    {
      tool: "bob",
      uses: "For the relay scan of the hive bees. For the AI tool of the hive wasps.",
    },
  ]);
});

test("the tool a link is for is listed before there is a relay with it", () => {
  assert.deepEqual(otherAccess(claude, [hive("bees")], "openrouter", []), [
    { tool: "openrouter", uses: "" },
    unused,
  ]);
  // One that needs nothing, or that Forager does not know, is not.
  for (const asked of ["codex", "claude", "contributing-heading", ""])
    assert.deepEqual(otherAccess(claude, [hive("bees")], asked, []), [unused], asked);
});

test("a key is said to be unused only when the relays are known", () => {
  assert.deepEqual(otherAccess(claude, null, "", []), []);
  assert.deepEqual(otherAccess(claude, null, "bob", []), [{ tool: "bob", uses: "" }]);
  // Its rows stay when the key is removed.
  assert.deepEqual(otherAccess({ tool: "claude" }, [], "", ["bob"]), [unused]);
});
