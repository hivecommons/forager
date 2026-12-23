# Hive's fake hub and a fake AI tool as a supported, versioned test fixture

**Hive issue:** [hivecommons/hive#24541](https://github.com/hivecommons/hive/issues/24541) — landed (issue closed)

**Design-table row:** "Hive's fake hub and a fake AI tool as a supported,
versioned test fixture".

## Summary

Publish the fake hub that hive's own tests already use, together with a fake
AI tool the relay can drive, as a versioned artifact (a container image, and
optionally a script) that tools built on hive can run in their CI to test
end to end without a live hive or any AI quota.

## Today

- `bin/test_backend_smoke.sh` writes a fake hub inline (a Node WebSocket
  server speaking the five message types the relay needs: challenge, accept
  auth, assign one task, answer pings, log every inbound frame as JSONL)
  ([`bin/test_backend_smoke.sh:236-290`](https://github.com/hivecommons/hive/blob/174bef3a02eafa63c2fb2f84aaa4d221f9386d90/bin/test_backend_smoke.sh#L236-L290)).
  `src/deploy/test_contribute_move.sh` has a Python one. Neither is published,
  versioned or documented for use outside hive, and neither serves the HTTP
  endpoints clients read.
- There is no fake AI tool: the smoke test drives a real backend.

## Proposed contract

A published image, for example `ghcr.io/hivecommons/hive-fakehub:<hive version>`,
documented in hive's docs, containing:

- **Fake hub.** Speaks the relay WebSocket protocol of that hive release,
  including the capability tokens that release advertises
  (`quota_hold_v1`, and `task_pause_v1`, `task_release_v1`, `login_hold_v1`
  once they exist), each switchable off by a setting so clients can test the
  "older hive" path. Serves `GET /api/hives`, `/api/contribute/register`,
  `/api/contribute/status`, `/api/contribute/check` and
  `/api/contribute/repositories` with fixture data.
- **Scripting.** Tasks to assign, and faults to inject (disconnect, revoke,
  quota refusal, login wall), set from a fixture file mounted into the
  container.
- **Inspection.** `GET /_fake/state` returns, as JSON, the leases the hub
  holds (by contributor and task), every frame received, and every task's
  outcome, so a test can assert "the hive holds no task for this contributor".
- **Fake AI tool.** A `fake-claude` backend binary in the contributor image
  (or a test image derived from it) that behaves like the CLI at the relay's
  seams: prints a ready prompt, works for a scripted time with output,
  can show the login wall or a quota refusal on request, and ends with a
  `HIVE_VERDICT` line. Selected with the backend setting, so the real relay
  and container are what is tested.
- **Versioning.** The fixture's tag matches the hive release; its fixture
  file and `/_fake/state` carry a `schema` version; changes follow the same
  add-only rule as other machine-readable output.

## Why

A client that drives the relay must prove its load-bearing guarantees (no
task started past a limit, no task left held after pause or quit) against the
real relay, on every pull request. Without a published fake hub each client
copies the one in `test_backend_smoke.sh` and drifts from the protocol;
without a fake AI tool each test run spends real quota and needs real
credentials in CI. Hive's own smoke and move tests could use the same
fixture.

## Fallback it replaced

Forager vendors a copy of the smoke test's fake hub, extends it with the HTTP
endpoints it needs, and tracks hive's protocol by hand. Its plan treats a
published fixture as required before its first release, because the vendored
copy cannot prove compatibility with a real hive release.

## Done when

- A versioned fake hub image is published with each hive release and
  documented.
- A fake AI tool backend is available to the relay in a container image.
- A client test can run the real relay against them and read the hub's lease
  state.
