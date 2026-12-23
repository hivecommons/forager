# hivectl: JSON output for commands that change things, relays in listings, and a capabilities command

**Hive issue:** [hivecommons/hive#24536](https://github.com/hivecommons/hive/issues/24536) — landed (issue closed)

**Design-table row:** "Machine-readable output from hivectl commands that
change things; relays in its listings; a version and capabilities command".

## Summary

1. Every hivectl command that changes state accepts `-o json` and prints one
   result object.
2. `hivectl hives list -o json` includes each profile's relays.
3. A new `hivectl capabilities -o json` reports hivectl's version, the
   versions of the output schemas it writes, and the features it supports.

## Today

- Read commands accept `-o json`; commands that change things print text
  only.
- `hives list -o json` prints the hive rows but not their relays: the relays
  are printed only in table mode, by `printHivesRelays`, with a hint to start
  one through `just`
  ([`src/pkg/hivectl/commands/hives.go:279-298`](https://github.com/hivecommons/hive/blob/174bef3a02eafa63c2fb2f84aaa4d221f9386d90/src/pkg/hivectl/commands/hives.go#L279-L298)).
- Exit codes are already stable: 0 success, 1 failure, 2 usage, 3 auth,
  4 connection, 5 API
  ([`src/pkg/hivectl/commands/root.go:18-22`](https://github.com/hivecommons/hive/blob/174bef3a02eafa63c2fb2f84aaa4d221f9386d90/src/pkg/hivectl/commands/root.go#L18-L22)).
- hivectl reports no version at all (`src/cmd/hivectl/main.go` sets none and
  there is no `version` command or `--version` flag), so there is no way to
  ask it which features it has short of probing its help text.

## Proposed contract

**Mutating commands.** With `-o json`, a command that changes state prints
exactly one object on stdout and nothing else there; human text goes to
stderr:

```json
{ "schema": "hive.result/v1", "ok": true, "command": "hives use", "target": "acme",
  "changed": true, "warnings": ["..."], "error": null }
```

On failure `ok` is false and `error` is `{ "code": "auth", "message": "..." }`,
matching the exit code. Covered at least: `hives add/use/remove/set`,
`hives hub adopt/follow/refresh`, `contribute login`, `contribute tokens revoke`,
and every `relay` verb from [hivectl-relay-control.md](hivectl-relay-control.md).

**Relays in listings.** Each hive row in `hives list -o json` gains
`"relays": [{ "name", "backend", "model", "effort" }]`, the fields the table
already shows.

**Capabilities.**

```json
{
  "schema": "hive.capabilities/v1",
  "hivectl_version": "6.4.0",
  "schemas": { "hive.result": 1, "hive.relay.status": 1, "hive.profiles": 1 },
  "features": ["relay.start", "relay.pause", "relay.hand_back", "relay.drain",
               "github.sign_in_stdin", "profiles.preserve_unknown"]
}
```

Rules: feature names are only ever added; a removed feature is a schema major
bump; readers ignore unknown features and fields.

## Why

A client that drives hivectl cannot tell from text whether a change happened,
partly happened or was refused with a warning, and text changes between
releases. Without a capabilities command a client must guess from the version
string which verbs exist, and cannot fall back cleanly when a feature is
missing. The same output serves scripts and CI.

## Fallback it replaced

Forager treats exit code 0 as success and anything else as failure with the
stderr text shown to the contributor, re-reads state with existing `-o json`
read commands after every change, and probes each feature it needs by running
the subcommand with `--help` and checking the exit code. A missing feature
switches to its documented fallback or, for one Forager cannot work without,
to a plain "hivectl too old" reason. Relays are read from the
profiles only through hivectl, never from the file.

## Done when

- Each listed mutating command supports `-o json` with the result object.
- `hives list -o json` includes relays.
- `hivectl capabilities -o json` exists and is documented, with a test that
  every advertised feature exists.
