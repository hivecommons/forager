import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { refusedForHttp } from "./hive-choice.ts";
import { serviceError } from "./service-error.ts";

const SERVICE = "../crates/forager-core/src/service/state_machine.rs";

test("the page knows the service's refusal of an unencrypted address", () => {
  // The service still refuses with that code; the words beside it may change
  // in any release, so the page decides on the code alone.
  const service = readFileSync(new URL(SERVICE, import.meta.url), "utf8");
  assert.match(service, /"HTTP_NOT_ACCEPTED"/);
  assert.equal(
    refusedForHttp(
      serviceError(
        "The address of home starts with http://, so the connection is not encrypted. Accept that on the Hives page first (HTTP_NOT_ACCEPTED)",
      ),
    ),
    true,
  );
  assert.equal(refusedForHttp(serviceError("the hive is full (JOIN_FAILED)")), false);
  assert.equal(refusedForHttp("the hive is full"), false);
});
