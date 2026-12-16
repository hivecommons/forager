# Hive change proposals for Forager

Forager is a Linux desktop app that lends a contributor's Claude Code to one
hive in the background, shows what it is doing, and pauses or stops it safely,
without a terminal. It reaches hive in exactly two ways: it runs **hivectl**
for everything local, and it calls hive's **public HTTP** endpoints. It never
reads hive's files itself, never imports hive's code and never touches the
container runtime directly.

Each file below is one proposal for [hivecommons/hive](https://github.com/hivecommons/hive),
written so it can be filed as an issue or RFC as it stands. Each states what
hive does today, the contract Forager would rely on, why, and what Forager does
until the change lands. Forager detects every capability at start-up, so none
of these is a flag day: an older hive gets the fallback, never a broken app.

The changes come from the table "Hive changes Forager depends on" in the
design document
[`docs/design/forager/decisions-and-research.md`](https://github.com/hivecommons/forager/blob/hive-session/43be56f3b6e1/docs/design/forager/decisions-and-research.md#hive-changes-forager-depends-on).
This set covers every row whose "Needed by" is **Forager core**. Row 1 is
widened here to include pause, resume and hand-back among the hivectl relay
commands, as the Forager core plan requires.

Source references point at hive `v6` at
[`174bef3a`](https://github.com/hivecommons/hive/tree/174bef3a02eafa63c2fb2f84aaa4d221f9386d90)
(2026-12-16); line numbers may drift.

| # | Design-table row (Forager core) | Proposal | Fallback until it lands |
| --- | --- | --- | --- |
| 1 | hivectl relay start, stop, status and drain without a hive checkout, with versioned machine-readable output (with pause, resume and hand-back added) | [hivectl-relay-control.md](hivectl-relay-control.md) | Needs a hive checkout and `just`; no pause or drain. Required before Forager's release. |
| 2 | Machine-readable output from hivectl commands that change things; relays in its listings; a version and capabilities command | [hivectl-json-and-capabilities.md](hivectl-json-and-capabilities.md) | Exit codes only; features probed through `--help` (hivectl has no version today). |
| 3 | A "paused" task state that keeps the lease up to a hive-set maximum hold | [paused-state-and-hand-back.md](paused-state-and-hand-back.md) | Hand the task back by about 25 minutes of pause. |
| 4 | An explicit message to hand a running task back | [paused-state-and-hand-back.md](paused-state-and-hand-back.md) | Stop the relay; the issue stays held until the lease lapses. |
| 5 | The relay telling the hive about an expired login | [login-and-quota-holds.md](login-and-quota-holds.md) | Forager notifies the contributor; the hive learns nothing. |
| 6 | Holding work by default when no quota reading is available | [login-and-quota-holds.md](login-and-quota-holds.md) | Forager refuses to start a relay whose quota it cannot see read. |
| 7 | A hivectl input for a GitHub sign-in made by Forager | [github-sign-in-input.md](github-sign-in-input.md) | Require a GitHub CLI sign-in. |
| 8 | A profiles schema policy so older tools never drop newer fields | [profiles-schema-policy.md](profiles-schema-policy.md) | Never edit profiles except through hivectl; pin a tested hivectl range. |
| 9 | Hive's fake hub and a fake AI tool as a supported, versioned test fixture | [fake-hub-fixture.md](fake-hub-fixture.md) | Vendor a copy of the smoke-test fake hub. Required before Forager's release. |
| 10 | AI tool sign-in from inside the contributor container with a browser link, if not already possible | [claude-sign-in-in-container.md](claude-sign-in-in-container.md) | Use a host Claude Code sign-in, or show the terminal command. |
| 11 | A short description of each hive, and how much open work it has, in the hub's listing | [hub-descriptions.md](hub-descriptions.md) | Show name and organisation; fetch open work per hive. |
| 12 | Hive recording which client a contributor registered through | [registering-client.md](registering-client.md) | None: Forager cannot measure its share of joins. |

Rows needed only by later Forager specs (snooze, statistics, task-needs-you
notifications, spending caps, Windows) are not proposed here.

## Filing

Each proposal is filed with hive by a person (Forager plan task "File the hive
change proposals with hive"), who then adds the hive issue link at the top of
the proposal under **Hive issue**.
