import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import * as choice from "./hive-choice.ts";

// Read through a cast, so the test also runs where it does not exist yet.
const { refusedForHttp } = choice as unknown as { refusedForHttp(failure: string): boolean };
const SERVICE = "../crates/forager-core/src/service/state_machine.rs";

test("the page knows the service's refusal of an unencrypted address", () => {
  const service = readFileSync(new URL(SERVICE, import.meta.url), "utf8");
  const text = /"HTTP_NOT_ACCEPTED",\s*format!\("([^"]+)"\)/.exec(service)?.[1] ?? "";
  assert.ok(text.startsWith("The address of {hive}"), text);
  assert.equal(refusedForHttp(`Could not join home: ${text}`), true);
  assert.equal(refusedForHttp("Could not join home: the hive is full"), false);
});
