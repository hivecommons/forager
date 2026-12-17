# hivectl: control a contributor relay without a hive checkout

**Hive issue:** [hivecommons/hive#24535](https://github.com/hivecommons/hive/issues/24535)

**Design-table row:** "hivectl relay start, stop, status and drain without a
hive checkout, with versioned machine-readable output", widened to include
pause, resume and hand-back.

## Summary

Add a `hivectl relay` command group that starts, stops, pauses, resumes,
drains and hands back a saved contributor relay, and reports its status, using
only the installed `hivectl` binary and the contributor container image. No
hive source checkout, no `just`, and machine-readable output on every verb.

## Today

- hivectl never launches a relay itself. The terminal UI runs
  `just contribute-hive-instance <name>` and stops one with
  `just contribute-stop <name>`, both from a Justfile found through
  `HIVE_JUSTFILE` or the working directory
  ([`src/pkg/tui/hives_relays.go:102-155`](https://github.com/hivecommons/hive/blob/174bef3a02eafa63c2fb2f84aaa4d221f9386d90/src/pkg/tui/hives_relays.go#L102-L155)).
  A contributor therefore needs a hive source checkout and `just` installed.
- The only control a running relay accepts from hivectl is a signal: SIGUSR1
  to reload its projection, delivered directly or through docker/podman
  ([`src/pkg/hivectl/relay_control.go:153-246`](https://github.com/hivecommons/hive/blob/174bef3a02eafa63c2fb2f84aaa4d221f9386d90/src/pkg/hivectl/relay_control.go#L153-L246)),
  and SIGTERM/SIGINT to exit
  ([`bin/contributor-relay.js`, `handleShutdownSignal`](https://github.com/hivecommons/hive/blob/174bef3a02eafa63c2fb2f84aaa4d221f9386d90/bin/contributor-relay.js#L16077-L16104)).
- Pausing exists only as the quota guard's `just contribute-quota pause-until-reset`
  / `resume` ([`Justfile:3512-3518`](https://github.com/hivecommons/hive/blob/174bef3a02eafa63c2fb2f84aaa4d221f9386d90/Justfile#L3512-L3518)), which holds new
  work but does not stop a running task.
- Status is a file the relay writes (`relay-status.json`, owner-only), whose
  location differs between native, container and rootless-Docker launches
  ([`src/docs/contributor-relay.md`](https://github.com/hivecommons/hive/blob/174bef3a02eafa63c2fb2f84aaa4d221f9386d90/src/docs/contributor-relay.md#L97)).

## Proposed contract

A new command group, all verbs taking a saved relay or profile name and
`-o json`:

| Command | Effect | Returns when |
| --- | --- | --- |
| `hivectl relay start <name> [--quota-reserve <percent>]` | Launches the relay in the contributor container (docker or podman, as `HIVE_CONTAINER_RUNTIME` or detection decides today), detached, logging to the instance directory. | The relay has written its first status, or failed. |
| `hivectl relay stop <name>` | Ends the relay. If it holds a task, hands it back first (see [paused-state-and-hand-back.md](paused-state-and-hand-back.md)). | The relay and its container have exited. |
| `hivectl relay drain <name>` | Stops asking for new work; the current task runs to completion; the relay then stays connected and idle. If paused, the relay unfreezes the current task without reopening assignments. `hivectl relay resume` undoes the drain. | Immediately, with the new state. |
| `hivectl relay pause <name>` | Freezes the current task's agent (no new tool calls or output) and, where the hub supports it, reports the task as paused. Takes no new work. | Agent activity has stopped (target: within 10 seconds). |
| `hivectl relay resume <name>` | Undoes pause or drain; the same task continues. | Immediately, with the new state. |
| `hivectl relay hand-back <name>` | Releases the current task to the hub at once and stays connected. | The hub has acknowledged the release, or a timeout. |
| `hivectl relay status <name>` | One snapshot; `--watch` streams one JSON object per line on every change. | — |

Status object (versioned; unknown fields must be ignored by readers, and
fields are only ever added within a `schema` major version):

```json
{
  "schema": "hive.relay.status/v1",
  "name": "default",
  "hive": "https://hub.example/hive-a",
  "state": "working | idle | draining | paused | held | stopped | error",
  "reason": "no_work | quota_guard | provider_quota | login_expired | model_not_accepted | ...",
  "isolation": { "runtime": "podman", "rootless": true, "capabilities_dropped": true },
  "task": { "id": "ct-...", "repo": "owner/repo", "number": 123, "kind": "issue", "title": "...",
            "started_at": "RFC 3339", "last_progress_at": "RFC 3339 or null",
            "paused_at": "RFC 3339 or null", "hold_deadline": "RFC 3339 or null" },
  "quota": { "source": "automatic | file | unprovisioned", "left_percent": 42, "reserve_percent": 20 }
}
```

Rules:

- Every verb is idempotent (pausing a paused relay succeeds and reports
  `paused`) and exits with hivectl's existing codes 0-5.
- Control reaches the relay through a channel the relay owns (for example a
  socket or control file in its instance directory), not through new signals,
  so it works the same for native, container and krun relays.
- No verb prints or takes a token on its command line.
- The verbs appear in the capabilities document proposed in
  [hivectl-json-and-capabilities.md](hivectl-json-and-capabilities.md), so a
  client can tell which ones a given hivectl has.

## Why

A desktop client, or any script, cannot drive a relay through a Justfile it
may not have, and cannot pause or drain one at all. Every client would
otherwise re-implement the launch recipe (mounts, runtime detection, rootless
Docker staging) and drift from it. Moving launch and control into hivectl also
lets the terminal UI drop its `just` dependency.

## Fallback until it lands

None that is good enough to ship: without `relay start` a client needs a hive
checkout and `just`, and without `pause`/`drain` it can only start and stop.
Forager's plan treats this change as required before its first release; until
then it can be developed against a checkout, using `just contribute-hive-instance`
and `just contribute-stop`, with pause and "no new tasks" disabled.

## Done when

- A machine with only hivectl, a container runtime and saved profiles can
  start, drain, pause, resume, hand back and stop a relay.
- Each verb has `-o json` output and is listed in `hivectl capabilities`.
- `relay status -o json` carries a `schema` field and is documented.
