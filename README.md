# Forager

A Linux desktop application for Hive contributors.

## Build on Linux

With Podman or Docker installed, run this from the checkout:

```sh
./scripts/build-linux.sh
```

The script builds the image defined in `ci/Containerfile` and uses it to
compile the TypeScript frontend and the Tauri app. The first run downloads
the image and dependencies; you do not need Rust, Node.js, or WebKitGTK
development headers on the host. The unbundled Linux binary is written to
`target/release/forager`. Running it requires a Linux desktop with WebKitGTK
4.1 installed.

The script prefers Podman when available. Set `CONTAINER_ENGINE=docker` to
select Docker explicitly. Add `--test` to build and run the Rust workspace
and frontend test suites, as CI does on every pull request. The Rust
workspace tests live in `crates/forager-core/tests/`; the frontend
tests are the `*.test.ts` files in `ui/`, run by `npm test` after a build.
Last, `scripts/launch-test.sh` starts the built app on a virtual display and
checks that it stays up and starts its background service.

On Linux, `cargo test --locked -p forager-core` runs the core and service
tests without building Tauri or requiring WebKitGTK.

Use `./scripts/build-linux.sh --coverage` to run the same checks and write
Rust workspace coverage to `target/lcov.info`. Linux CI collects this
report on x86_64 and uploads it to Codecov.

## Finding your Forager version

Forager does not show the version it is running: the window only names a
version when a newer release is available, the tray shows none, and the
unbundled binary has no `--version` flag. To find the version you are
running:

- **Flatpak install**: `flatpak info io.github.hivecommons.Forager` prints
  the version of the installed app.
- **Built from source**: the `version` under `[workspace.package]` in
  `Cargo.toml` is the checkout's version. Unreleased checkouts share a
  version, so also note the commit you built from, `git rev-parse HEAD`
  in the checkout.

## Browser sign-in

Forager uses an existing GitHub CLI sign-in. Without one, it signs in to
GitHub in the browser through hive's own GitHub login, the public client ID
`Ov23ligE2p0gjXg6xAUf` that hive dashboards use for device sign-in, so no
separate OAuth app is needed. `FORAGER_GITHUB_CLIENT_ID`, at build time or at
launch, replaces it with another device-flow OAuth app. The app requests
`repo`, `read:org`, and `workflow` scopes.

GitHub browser sign-in needs hivectl's `github.sign_in_stdin` feature.
Claude Code browser sign-in needs `ai_login.claude` and Claude Code installed
on the host. First run shows the CLI steps when either browser flow is
unavailable. After a browser sign-in, hivectl keeps the GitHub token in
`~/.config/hive/gh/hosts.yml`; Forager only checks that the file exists, so the
sign-in still counts after a restart. [GitHub device flow](https://docs.github.com/en/apps/oauth-apps/building-oauth-apps/authorizing-oauth-apps#device-flow)

## Hive hub

Forager lists the hives on `https://hive.hivecommons.dev` unless
`FORAGER_HUB_URL` names another hub. Set it at launch to point Forager at a
different hub, such as a self-hosted one.

## When Forager refuses to start work

Forager starts the relay with your quota reserve and holds new tasks once
the quota left reaches it, resuming after the reset. It refuses to start, or
stops, a relay when:

- the hive reports no version, or one below the minimum Forager supports;
- the relay does not run its tasks in a Podman, Docker or krun container;
- the quota cannot be read, or the relay cannot be held at the reserve.

The window shows the reason in each case.

The relay verbs Forager drives (`relay start`, `pause`, `resume`, `drain`,
`hand-back` and `stop`) landed in hive
([hivecommons/hive#24535](https://github.com/hivecommons/hive/issues/24535),
closed). They reach you with a hivectl release that includes them; an older
hivectl lacks them. Forager codes against
[the relay-control contract](docs/hive-changes/hivectl-relay-control.md) and
fails safe: with a hivectl that predates the verbs, Start stops with "This
hivectl cannot start or control relays yet", and when the relay's status does
not report the quota it stops with "Cannot measure quota; not starting work".
Run `hivectl capabilities` to see which relay verbs your hivectl has.

## Seeing what Forager is doing

Once you start, the window shows the Simple View: the hive, repository,
issue or pull request, how long the task has run, its progress, and Pause
and "No new tasks". Working, paused, idle and needs attention each have
their own words, colour and mark, and a screen reader hears each change.

Where the desktop has a tray (a StatusNotifierItem host, as on KDE, or GNOME
with an AppIndicator extension), Forager shows the same states as a tray
icon, and closing the window leaves the icon running; its menu reopens the
window or hides the icon. If the background service connection is lost, the
tray and the window title say "Not connected" until it returns. Launching
Forager again opens the running one's window rather than adding a second
icon. Without a tray, the window title carries the state
(`Forager — Paused`) and a desktop notification says when Forager comes to
need attention. Set `FORAGER_NO_TRAY=1` to try the no-tray behaviour on a
desktop that has one. Forager checks for a tray once, when the window
process starts.

## Logs

Both Forager processes — the window and the `--service` background process —
write diagnostic logs as daily-rotated `forager.log.<date>` files under the XDG
state dir. For a binary run from a checkout that is `~/.local/state/forager`;
the Flatpak runs both processes in its sandbox, where the state dir is the
app's own, `~/.var/app/io.github.hivecommons.Forager/state/forager`. About a
week of daily files is kept; older ones are removed. Nothing leaves the
machine.

The background service runs with its stderr discarded, so these files are the
only readable record of service-side failures — service startup errors, socket
accept errors, the lost-connection warnings behind a tray or title that says
"Not connected", and update-check failures. If the directory cannot be
written, say on a read-only home, logs go to stderr instead. When reporting a
bug, attach the log file for the day it happened; the bug report template asks
for it.

## More documentation

- [Releasing Forager](docs/releasing.md): build and verify the Flatpak bundles
  and publish tagged releases.
- [Forager on Flathub](docs/flathub.md): the from-source Flathub manifest,
  the CI check that builds it, and the submission steps.
- [Permissions](docs/permissions.md): what Forager requests beyond the
  standard app sandbox, and why.
- [Security policy](SECURITY.md): how to report vulnerabilities privately
  and what Forager treats as security-sensitive.
- [Hive change proposals](docs/hive-changes/README.md): the changes Forager
  needs in hive, and what it does until each lands.
- [Code of Conduct](CODE_OF_CONDUCT.md): the standards of behavior for
  everyone taking part in Forager, and where to report problems privately.
