# hivectl: a profiles schema policy so older tools never drop newer fields

**Hive issue:** [hivecommons/hive#24540](https://github.com/hivecommons/hive/issues/24540) — landed (issue closed)

**Design-table row:** "A profiles schema policy so older tools never drop newer
fields".

## Summary

Write down, test and enforce how `~/.config/hive/profiles.yml` evolves: within
one version, fields are only added and every writer preserves fields it does
not know; a change an older reader would misread bumps the version, which
older writers already refuse to touch.

## Today

- The file carries `version`; `ProfilesVersion` is 1
  ([`src/pkg/hivectl/profiles.go:46`](https://github.com/hivecommons/hive/blob/174bef3a02eafa63c2fb2f84aaa4d221f9386d90/src/pkg/hivectl/profiles.go#L46)).
  A hivectl that meets a newer version refuses to rewrite it ("upgrade hivectl
  rather than letting it rewrite a file it cannot fully read",
  [`profiles.go:528`](https://github.com/hivecommons/hive/blob/174bef3a02eafa63c2fb2f84aaa4d221f9386d90/src/pkg/hivectl/profiles.go#L528)).
  That covers version bumps.
- Within one version, the file is decoded into fixed structs
  (`Profile`, `ProfileSet`) and re-encoded on every save
  ([`profiles.go:83-106`, `:777`](https://github.com/hivecommons/hive/blob/174bef3a02eafa63c2fb2f84aaa4d221f9386d90/src/pkg/hivectl/profiles.go#L777)).
  A field added in a later release without a version bump (as `relays`,
  `selection`, `audit_level` were) is silently dropped when an older hivectl,
  or the terminal UI built from it, saves the file.
- No document states which kind of change needs a bump.

## Proposed contract

1. **Additive changes keep the version.** A new optional field whose absence
   means the old behaviour does not bump `version`.
2. **Writers preserve unknown fields.** Every hivectl save keeps keys it does
   not recognise, at the top level, in each profile and in each relay (for
   example by decoding into `yaml.Node` alongside the structs, or an inline
   `map[string]any` per struct), and keeps their values byte-equivalent.
3. **Everything else bumps the version**: a renamed or removed field, a
   changed meaning, or a field whose absence an older reader would misread.
   Older hivectl already refuses to rewrite a newer version.
4. **The policy is documented** in hive's profile reference, with a round-trip
   test: a file with unknown keys at every level survives load-and-save.
5. **Advertised** as feature `profiles.preserve_unknown` in
   `hivectl capabilities` (see [hivectl-json-and-capabilities.md](hivectl-json-and-capabilities.md)),
   so a client knows the hivectl it drives is safe to share the file with.

Forager itself never writes this file; it changes profiles only through
hivectl. The risk is two hivectl releases (one bundled or pinned for a client,
one the contributor installed) taking turns saving it.

## Why

A contributor may use a desktop client, the CLI and the terminal UI on the
same profiles. If any of them is older, today it can silently erase a newer
field the next time it saves, for example a relay definition, and nothing
reports the loss.

## Fallback it replaced

Forager pins a tested range of hivectl versions, changes profiles only through
hivectl, and re-reads them after every change to detect a lost field, warning
the contributor if one disappears.

## Done when

- The policy is in hive's documentation.
- A load-and-save round trip preserves unknown keys at every level, with a
  test.
- `hivectl capabilities` lists `profiles.preserve_unknown`.
