# Forager

A Linux desktop application for Hive contributors.

## What Forager needs on the host

Forager does not do hive work by itself: it drives the `hivectl`
command-line tool for every hive interaction — joining a hive, signing in,
starting, pausing and stopping the relay — and runs each task the relay
takes in a container. The first-run screen checks for everything below and
names a fix for whatever is missing.

- **hivectl**, the hive command-line client. Forager looks for `hivectl` on
  your `PATH` (there is no setting for another path yet) and refuses to
  start work when the version it reports is below 0.1.0. Controlling
  relays also needs a hivectl that carries the relay verbs (`relay start`,
  `pause`, `resume`, `drain`, `hand-back`, `stop`). They landed in hive's
  v6 line ([hivecommons/hive#24535](https://github.com/hivecommons/hive/issues/24535),
  closed) and first shipped in release v6.318.0 (2026-12-19), so any
  current hivectl has them; run `hivectl capabilities` to see which relay
  verbs yours reports. Where to get hivectl:

  - Extract it from the hive container image. This needs no Go toolchain,
    only Podman or Docker — the same runtime Forager needs anyway:

    ```sh
    mkdir -p ~/.local/bin
    podman create --name hivectl-extract ghcr.io/hivecommons/hive:stable
    podman cp hivectl-extract:/usr/local/share/hive/hivectl ~/.local/bin/hivectl
    podman rm hivectl-extract
    ```

    Replace `podman` with `docker` to do the same with Docker, and make
    sure `~/.local/bin` is on your `PATH`. On a host installed with hive's
    `bin/hive-podman-setup.sh` this is already done: the installer keeps a
    hivectl at `~/.local/bin/hivectl` (rootless) or
    `/usr/local/bin/hivectl` (rootful) and refreshes it on every re-run.

  - Build it from a hive source checkout with Go:

    ```sh
    git clone https://github.com/hivecommons/hive
    cd hive
    (cd src && go build -o ../bin/hivectl ./cmd/hivectl)
    ```

    then put that `bin/hivectl` on your `PATH`, or run hive's
    `bin/hivectl-bootstrap.sh`, which extracts the binary from a release
    image into the checkout's `./bin/hivectl` for you.

  hive documents hivectl, and these routes, in
  [its own docs](https://github.com/hivecommons/hive/blob/v6/src/docs/hivectl.md).

- **A container runtime**: Podman (recommended) or Docker. The relay runs
  each task in a container, so Forager refuses to start work without one.

- **A GitHub sign-in**: an existing GitHub CLI (`gh`) sign-in, or Forager's
  browser sign-in; see [Browser sign-in](#browser-sign-in).

- **Claude Code**, installed on the host, to sign in to Claude Code; see
  [Browser sign-in](#browser-sign-in).

Inside the Flatpak, Forager spawns hivectl, `gh`, `claude` and the
container runtime on the host through the Flatpak portal, so all of the
above must be installed on the host itself.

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
Run `hivectl capabilities` to see which relay verbs your hivectl has;
[What Forager needs on the host](#what-forager-needs-on-the-host) says where
to get a hivectl that has them.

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

## More documentation

- [Releasing Forager](docs/releasing.md): build and verify the Flatpak bundles
  and publish tagged releases.
- [Forager on Flathub](docs/flathub.md): the from-source Flathub manifest,
  the CI check that builds it, and the submission steps.
- [Permissions](docs/permissions.md): what Forager requests beyond the
  standard app sandbox, and why.
- [Hive change proposals](docs/hive-changes/README.md): the changes Forager
  needs in hive, and what it does until each lands.
- [Code of Conduct](CODE_OF_CONDUCT.md): the standards of behavior for
  everyone taking part in Forager, and where to report problems privately.
