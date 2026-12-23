# Hub listing: a short description and open work for each hive

**Hive issue:** [hivecommons/hive#24543](https://github.com/hivecommons/hive/issues/24543) — landed (issue closed)

**Design-table row:** "A short description of each hive, and how much open
work it has, in the hub's listing".

## Summary

Add a short, owner-written description and a count of open contributor work
to each entry of the hub's hive listing, `GET /api/hives`.

## Today

- Each entry carries `id`, `registry_id`, `project_name`, `org`, `hub_url` and
  `dashboard_url`, and nothing a newcomer could choose by
  ([`src/pkg/hivectl/hub_discovery.go:41-48`](https://github.com/hivecommons/hive/blob/174bef3a02eafa63c2fb2f84aaa4d221f9386d90/src/pkg/hivectl/hub_discovery.go#L41-L48)).
- Open work is available only per hive, from that hive's
  `GET /api/contribute/status`, one request per hive.

## Proposed contract

Each entry of `GET /api/hives` gains two optional fields:

```json
{
  "id": "...", "project_name": "Forager", "org": "hivecommons", "hub_url": "...",
  "description": "Desktop app for lending your AI tool to a hive.",
  "open_work": { "count": 14, "as_of": "2026-12-16T19:40:00Z" }
}
```

- `description`: plain text, at most 200 characters, no markup or links, set
  by the hive owner in the hive's configuration (for example
  `hive.description`). Absent when unset. Clients display it as text only.
- `open_work.count`: the number of tasks the hive would currently offer to a
  newcomer-tier contributor, from the same source as
  `/api/contribute/status`; `as_of` says how fresh it is. Absent when the hub
  has no recent figure. No repository or issue names are exposed.
- Both are additive; readers ignore unknown fields, and `DiscoverHubHives`
  keeps its no-redirect, capped-body, no-credentials rules.

## Why

Someone joining a hive for the first time needs to know what the hive works
on and whether it has anything to do, before they lend their quota to it.
Today a client must show bare project names and make one request per hive to
find out which have work.

## Fallback it replaced

Forager shows each hive's project name and organisation, and fetches open work
from each hive's `/api/contribute/status` in turn, showing "unknown" for any
that do not answer.

## Done when

- `GET /api/hives` entries can carry `description` and `open_work`, set from
  hive configuration and the hive's queue.
- The fields are documented in hive's API reference.
