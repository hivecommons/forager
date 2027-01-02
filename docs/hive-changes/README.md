# Hive change proposals for Forager

Forager lends a contributor's Claude Code to one hive in the background, shows
what it is doing, and pauses or stops it safely, without a terminal. Its pages
run in the browser, served by one program on the contributor's Linux computer.
It reaches hive in exactly two ways: it runs **hivectl** for everything local,
and it calls hive's **public HTTP** endpoints. It never reads hive's files
itself, never imports hive's code and never touches the container runtime
directly.

Each file below is one proposal for [hivecommons/hive](https://github.com/hivecommons/hive),
written so it could be filed as an issue or RFC as it stands. Each states what
hive did at the time, the contract Forager relies on, why, and the fallback
Forager used until the change landed. Forager detects every capability at
start-up, so none of these was a flag day: an older hive gets the fallback,
never a broken app.

Every proposal has since landed in hive: all ten filed issues,
[#24535](https://github.com/hivecommons/hive/issues/24535) through
[#24544](https://github.com/hivecommons/hive/issues/24544), are closed. The
files stay as the record of the contracts Forager codes against and the
fallbacks an older hive still gets; they are history now, not outstanding
requests.

The changes come from the table "Hive changes Forager depends on" in the
design document
[`docs/design/forager/decisions-and-research.md`](https://github.com/hivecommons/forager/blob/hive-session/43be56f3b6e1/docs/design/forager/decisions-and-research.md#hive-changes-forager-depends-on).
This set covers every row whose "Needed by" is **Forager core**. Row 1 is
widened here to include pause, resume and hand-back among the hivectl relay
commands, as the Forager core plan requires.

Source references point at hive `v6` at
[`174bef3a`](https://github.com/hivecommons/hive/tree/174bef3a02eafa63c2fb2f84aaa4d221f9386d90)
(2026-12-16); line numbers may drift.

| # | Design-table row (Forager core) | Proposal | Hive issue | Fallback it replaced |
| --- | --- | --- | --- | --- |
| 1 | hivectl relay start, stop, status and drain without a hive checkout, with versioned machine-readable output (with pause, resume and hand-back added) | [hivectl-relay-control.md](hivectl-relay-control.md) | [#24535](https://github.com/hivecommons/hive/issues/24535), closed | Needs a hive checkout and `just`; no pause or drain. Was required before Forager's release. |
| 2 | Machine-readable output from hivectl commands that change things; relays in its listings; a version and capabilities command | [hivectl-json-and-capabilities.md](hivectl-json-and-capabilities.md) | [#24536](https://github.com/hivecommons/hive/issues/24536), closed | Exit codes only; features probed through `--help` (hivectl had no version then). |
| 3 | A "paused" task state that keeps the lease up to a hive-set maximum hold | [paused-state-and-hand-back.md](paused-state-and-hand-back.md) | [#24537](https://github.com/hivecommons/hive/issues/24537), closed | Hand the task back by about 25 minutes of pause. |
| 4 | An explicit message to hand a running task back | [paused-state-and-hand-back.md](paused-state-and-hand-back.md) | [#24537](https://github.com/hivecommons/hive/issues/24537), closed | Stop the relay; the issue stays held until the lease lapses. |
| 5 | The relay telling the hive about an expired login | [login-and-quota-holds.md](login-and-quota-holds.md) | [#24538](https://github.com/hivecommons/hive/issues/24538), closed | Forager notifies the contributor; the hive learns nothing. |
| 6 | Holding work by default when no quota reading is available | [login-and-quota-holds.md](login-and-quota-holds.md) | [#24538](https://github.com/hivecommons/hive/issues/24538), closed | Forager refuses to start a relay whose quota it cannot see read. |
| 7 | A hivectl input for a GitHub sign-in made by Forager | [github-sign-in-input.md](github-sign-in-input.md) | [#24539](https://github.com/hivecommons/hive/issues/24539), closed | Require a GitHub CLI sign-in. |
| 8 | A profiles schema policy so older tools never drop newer fields | [profiles-schema-policy.md](profiles-schema-policy.md) | [#24540](https://github.com/hivecommons/hive/issues/24540), closed | Never edit profiles except through hivectl; pin a tested hivectl range. |
| 9 | Hive's fake hub and a fake AI tool as a supported, versioned test fixture | [fake-hub-fixture.md](fake-hub-fixture.md) | [#24541](https://github.com/hivecommons/hive/issues/24541), closed | Vendor a copy of the smoke-test fake hub. Was required before Forager's release. |
| 10 | AI tool sign-in from inside the contributor container with a browser link, if not already possible | [claude-sign-in-in-container.md](claude-sign-in-in-container.md) | [#24542](https://github.com/hivecommons/hive/issues/24542), closed | Use a host Claude Code sign-in, or show the terminal command. |
| 11 | A short description of each hive, and how much open work it has, in the hub's listing | [hub-descriptions.md](hub-descriptions.md) | [#24543](https://github.com/hivecommons/hive/issues/24543), closed | Show name and organisation; fetch open work per hive. |
| 12 | Hive recording which client a contributor registered through | [registering-client.md](registering-client.md) | [#24544](https://github.com/hivecommons/hive/issues/24544), closed | None: Forager cannot measure its share of joins. |

Rows needed only by later Forager specs (snooze, statistics, task-needs-you
notifications, spending caps, Windows) are not proposed here.

## Filing

Each proposal was filed with hive by a person (Forager plan task "File the hive
change proposals with hive"), who added the hive issue link at the top of the
proposal under **Hive issue**. Every filed issue is now closed; the table above
links each one.
