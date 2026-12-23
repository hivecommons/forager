# A "paused" task state with a hive-set maximum hold, and an explicit hand-back

**Hive issue:** [hivecommons/hive#24537](https://github.com/hivecommons/hive/issues/24537) — landed (issue closed)

**Design-table rows:** "A 'paused' task state that keeps the lease up to a
hive-set maximum hold" and "An explicit message to hand a running task back".
They share one lease model, so they are proposed together; hive may file them
as two issues.

## Summary

1. A relay may report a running task as **paused**. The hub keeps the lease
   and the hold on the issue while paused, up to a maximum the hive sets
   (default 60 minutes), and tells the relay that maximum.
2. A relay may **hand a running task back** with one explicit frame. The hub
   releases the lease, the claim and the hold at once, books no failure, and
   offers the issue to others immediately.

## Today

- The lease lives for `leaseTTL`, 30 minutes from the last accepted
  `task_progress`. Every release path (`task_complete`, `task_failed`, a
  `ready` that abandons, operator requeue or yank, the wedged-task backstop)
  revokes it; a plain socket drop does not, and an unexpired lease keeps the
  issue held from every other contributor
  ([`src/docs/contributor-relay.md:2541-2606`](https://github.com/hivecommons/hive/blob/174bef3a02eafa63c2fb2f84aaa4d221f9386d90/src/docs/contributor-relay.md#L2541-L2606)).
- The relay's own `MAX_TASK_DURATION_MS` (30 minutes) is a progress lease:
  a task with no new pane output for 30 minutes is failed
  ([same file, "The relay's max-duration ceiling is a progress lease"](https://github.com/hivecommons/hive/blob/174bef3a02eafa63c2fb2f84aaa4d221f9386d90/src/docs/contributor-relay.md#the-relays-max-duration-ceiling-is-a-progress-lease)).
  A frozen agent produces no output, so a pause today ends as a failure.
- There is no hand-back frame. The closest paths are `task_failed` (counts
  toward the issue's failure cooldown and quarantine) and an unsolicited
  `ready` while holding a task, which the hub books as `abandoned_handback`
  with a cooldown ([`bin/contributor-relay.js:10355-10370`](https://github.com/hivecommons/hive/blob/174bef3a02eafa63c2fb2f84aaa4d221f9386d90/bin/contributor-relay.js#L10355-L10370)).
  Stopping the relay (SIGTERM) only drops the socket, so the issue stays held
  for up to 30 minutes and nobody else can work it.

## Proposed contract

### Paused state

Advertised by the hub as `task_pause_v1` in `auth_ok.server_capabilities`,
with the hive's limit:

```jsonc
// hub → relay, in auth_ok
{ "server_capabilities": ["task_pause_v1", "task_release_v1"], "task_pause_max_hold_s": 3600 }

// relay → hub
{ "type": "task_paused",  "task_id": "ct-...", "task_gen": 7 }
{ "type": "task_resumed", "task_id": "ct-...", "task_gen": 7 }
```

- While paused the hub keeps the lease, the issue hold and the issue claim,
  and does not run the wedged-task backstop. The lease's expiry becomes
  `paused_at + task_pause_max_hold_s`; `task_resumed` returns it to the normal
  progress-renewed `leaseTTL`.
- When the maximum hold passes, the hub releases the task exactly as for a
  hand-back below (no failure booked) and sends `task_revoke` with reason
  `pause_hold_expired`.
- The relay stops its own progress watchdog while paused and restarts it on
  resume. A paused relay sends no `ready` and declines pushed assignments.
- A pause survives a reconnect: the relay re-states `task_paused` after
  re-adopting the task, as it re-states a quota hold today.
- `task_pause_max_hold_s` is a hive setting (for example
  `governor.contributors.pause_max_hold_s`, default 3600). A hive may set 0 to
  refuse pauses; the hub then omits `task_pause_v1`.
- Status: `hivectl relay status` reports `state: "paused"`, `paused_at` and
  `hold_deadline` (see [hivectl-relay-control.md](hivectl-relay-control.md)).

### Hand-back

Advertised as `task_release_v1`:

```jsonc
// relay → hub
{ "type": "task_release", "task_id": "ct-...", "task_gen": 7,
  "reason": "contributor_paused_too_long | contributor_quit | contributor_hand_back" }
// hub → relay
{ "type": "task_released", "task_id": "ct-..." }
```

- The hub revokes the lease, releases the issue claim (with the forge release
  marker, as for other early releases), books no failure, no quarantine step
  and no reclaim cooldown for the issue, and may offer it to another
  contributor at once.
- The relay stops the agent, leaves any pushed branch in place (it is a normal
  contributor branch the next worker may build on), and does not ask for work
  until told to.
- `hivectl relay hand-back` and `hivectl relay stop` send it; `stop` waits for
  `task_released` (bounded, for example 10 seconds) before exiting.

## Why

A contributor who steps away needs to freeze their agent without losing the
task, and without holding an issue other people could be working on for an
unbounded time. Today they can do neither: freezing fails the task after 30
minutes, and stopping strands the issue for up to 30 minutes. Hive gains a
clear, bounded rule for pauses that the hive owner controls, and stops booking
quits as failures or disconnects.

## Fallback it replaced

- **No paused state:** Forager freezes the agent locally (through the relay
  control in [hivectl-relay-control.md](hivectl-relay-control.md)) and hands
  the task back after about 25 minutes of pause, leaving a margin before the
  30-minute lease and progress watchdog. With the paused state it hands back
  about 5 minutes before the hive's maximum hold.
- **No hand-back frame:** Forager stops the relay, tells the contributor the
  issue stays held by the hive for up to 30 minutes, and never restarts the
  relay on that task.

## Done when

- A relay can pause a task for up to the hive's maximum and resume it with the
  lease intact, across a reconnect, with no failure booked.
- A pause past the maximum is released without a failure and the relay is told.
- `task_release` releases lease, claim and hold at once with no failure or
  cooldown, and the issue can be assigned to someone else immediately.
- Both are advertised as capabilities, and a relay or hub without them behaves
  exactly as today.
