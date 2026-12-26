import assert from "node:assert/strict";
import { test } from "node:test";
import { continueNote, LINKS, linkText, setupSteps } from "./setup-steps.ts";
import type { Help } from "./setup-steps.ts";

const missing = { Missing: { fix: "do this" } };
const ok = "Ok" as const;
const ready = { container_runtime: ok, hivectl: ok, github_signin: ok, claude_signin: ok };
const nothing = {
  container_runtime: missing,
  hivectl: missing,
  github_signin: missing,
  claude_signin: missing,
};
const help = (part: Partial<Help>): Help => ({
  todo: "do it",
  command: null,
  note: null,
  link: null,
  ...part,
});
const said = (steps: ReturnType<typeof setupSteps>) =>
  Object.values(steps).map((step) => `${step.state}: ${step.status}`);

test("only the first step that fails is open", () => {
  assert.deepEqual(said(setupSteps(nothing)), [
    "failing: Do this first",
    "waiting: Next",
    "waiting: After hivectl",
    "waiting: After hivectl",
  ]);
  assert.deepEqual(said(setupSteps({ ...nothing, container_runtime: ok, hivectl: ok })), [
    "ready: Ready",
    "ready: Ready",
    "failing: Do this now",
    "waiting: Next",
  ]);
});

test("a step that passed stays passed below one that fails", () => {
  assert.deepEqual(said(setupSteps({ ...ready, hivectl: missing })), [
    "ready: Ready",
    "failing: Do this now",
    "ready: Signed in",
    "ready: Signed in",
  ]);
});

test("Claude Code is no step when agy is lent", () => {
  const checks = { ...ready, claude_signin: missing };
  assert.equal(setupSteps(checks, "agy").claude_signin, undefined);
  assert.equal(continueNote(checks, {}, "agy"), "All checks passed. Click Continue to proceed.");
});

test("the line beside Continue names the step to do", () => {
  const helps = {
    container_runtime: help({ todo: "install a container runtime" }),
    claude_signin: help({ todo: "sign in to Claude Code" }),
  };
  assert.equal(continueNote(nothing, helps), "Step 1 of 4: install a container runtime.");
  assert.equal(
    continueNote({ ...ready, claude_signin: missing }, helps),
    "Step 4 of 4: sign in to Claude Code.",
  );
  assert.equal(
    continueNote({ ...ready, container_runtime: missing }, helps),
    "One step left: container runtime.",
  );
  assert.equal(
    continueNote({ ...ready, github_signin: missing }, {}, "claude", "waiting for you"),
    "Step 3 of 4: waiting for you.",
  );
});

test("each link goes to a page on the web that is fixed here", () => {
  for (const { text, address } of Object.values(LINKS)) {
    assert.notEqual(text, "");
    assert.equal(new URL(address).protocol, "https:");
  }
  const podman = { link: "podman_install" };
  assert.equal(linkText(help({ ...podman, command: "a command" })), "Other systems");
  assert.equal(linkText(help(podman)), "How to install Podman");
  assert.equal(linkText(help({})), "");
});
