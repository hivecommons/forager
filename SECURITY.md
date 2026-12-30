# Security Policy

## Reporting a vulnerability

Report security vulnerabilities privately by email to
[andy@clubanderson.com](mailto:andy@clubanderson.com). Please do not open a
public issue, or comment on an existing one, for anything security-sensitive.

Include what you can of: a description of the issue, steps or a proof of
concept, the version or commit you tested, and how you found it. You will get
an acknowledgement, and we will coordinate the fix and the disclosure with
you before anything is published.

## What counts as security-sensitive

Forager runs on a contributor's desktop and handles credentials and host
processes, so in particular:

- GitHub OAuth device-flow sign-in and token handling
  (`crates/forager-core/src/signin/github.rs`), including the token passed
  to `hivectl` on standard input and the sign-in state hivectl keeps under
  `~/.config/hive`.
- Spawning and controlling processes on the host — `hivectl`, `gh`,
  `claude`, `podman` and `docker` — including anything reachable through
  the Flatpak portal (see [permissions](docs/permissions.md)).
- Downloading, verifying and installing hivectl
  (`crates/forager-core/src/hive/hivectl/download.rs`).
- The authenticated Unix socket between the window process and the
  background service (`crates/forager-core/src/protocol.rs` and
  `crates/forager-core/src/service/socket.rs`).

Reports about these paths are especially welcome. When in doubt, report
privately and let us decide.

## Supported versions

No full release has been published yet. The newest tagged releases are the
pre-releases [`v0.1.0-rc1`](https://github.com/hivecommons/forager/releases/tag/v0.1.0-rc1)
and [`v0.1.0-rc2`](https://github.com/hivecommons/forager/releases/tag/v0.1.0-rc2),
which report the same version, so people can be running either. From the
next build on, every published build has a number of its own, numbered by
year, month and count
([#920](https://github.com/hivecommons/forager/issues/920)).

Only the newest tagged release is supported. Security fixes land on `main`
and reach installed users — including everyone on a pre-release, who
install the fix by hand from the releases page — with the next release cut
after the fix; no older tag gets its own fix. Keep this section current in
the same pull request that publishes a new tag, as
[docs/releasing.md](docs/releasing.md) keeps
[`known-bad-releases.json`](known-bad-releases.json) and the metainfo
`<releases>` list.
