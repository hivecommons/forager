# Forager

A Linux desktop application for Hive contributors.

## Install

Forager is **not yet released**: the repository has no published GitHub
release, so today there is no release to download — [build from
source](#build-on-linux) to run it, or install a
[test bundle of `main`](docs/releasing.md#test-bundles-of-main). Flathub is the chosen permanent install
source, and the first submission is being prepared
([#137](https://github.com/hivecommons/forager/issues/137)); once Flathub
accepts it, install Forager from your software store (GNOME Software,
Discover) or with:

```sh
flatpak install flathub io.github.hivecommons.Forager
```

Until Flathub accepts the submission, GitHub releases are the install
source: each carries Flatpak bundles for x86_64 and ARM64
(`Forager-x86_64.flatpak`, `Forager-aarch64.flatpak`) plus a matching
`.sha256` checksum. Once the first release is published, download the pair
for the architecture `uname -m` reports from the [releases
page](https://github.com/hivecommons/forager/releases), then verify and
install it (example for x86_64):

```sh
sha256sum --check Forager-x86_64.flatpak.sha256
flatpak install --user ./Forager-x86_64.flatpak
flatpak run io.github.hivecommons.Forager
```

The bundle uses the GNOME runtime from Flathub, so the install fetches that
runtime too; add the Flathub remote first if your distribution has not
configured it:

```sh
flatpak remote-add --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
```

[Releasing Forager](docs/releasing.md) documents how the bundles are built,
tested and published.

## What Forager needs on the host

Forager does not do hive work by itself: it drives the `hivectl`
command-line tool for every hive interaction — joining a hive, signing in,
starting, pausing and stopping the relay — and runs each task the relay
takes in a container. The first-run screen checks for everything below and
names a fix for whatever is missing; [Getting started](docs/getting-started.md)
walks through that screen, joining a hive and the consent statement.

- **hivectl**, the hive command-line client. Forager looks for `hivectl` on
  your `PATH` (there is no setting for another path yet) and refuses to
  start work when the version it reports is below 0.1.0. Controlling
  relays also needs a hivectl that carries the relay verbs (`relay start`,
  `pause`, `resume`, `drain`, `hand-back`, `stop`). They landed in hive's
  v6 line ([hivecommons/hive#24535](https://github.com/hivecommons/hive/issues/24535),
  closed) and first shipped in release v6.318.0 (2026-12-19), so any
  current hivectl has them; run `hivectl capabilities` to see which relay
  verbs yours reports. Where to get hivectl:

  - Let Forager download it. When hivectl is missing and hive's latest
    release has a signed `hivectl-linux-<arch>` for your computer, the
    first-run screen shows **Download and install hivectl**. Forager checks
    the SHA-256 checksum and the cosign bundle, which must be from hive's
    release workflow, before it writes `~/.local/bin/hivectl`. It installs
    nothing that fails either check. Without the button, the release has no
    such file or GitHub did not answer: use one of the ways below.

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
  [Browser sign-in](#browser-sign-in). Only needed when Claude Code is the AI
  tool you lend. agy, the other one, is not installed on the host: it runs in
  the relay's container, where you
  [sign in to it](docs/getting-started.md#signing-in-to-agy) after the first
  Start.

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

### End-to-end tests

Besides the suites above, Linux CI runs a Playwright suite against the
built UI: the `a11y` job in `.github/workflows/ci.yml` serves `dist/` on
port 5173 and drives the pages in `tests/ui/` — `a11y.spec.ts`,
`activity.spec.ts`,
`app-prototype.spec.ts`,
`choose-hive.spec.ts`, `dark-contrast.spec.ts`, `first-run.spec.ts`,
`help-page.spec.ts`,
`hives-page.spec.ts`,
`light-contrast.spec.ts`,
`preferences.spec.ts`,
`permissions-page.spec.ts`,
`consent-page.spec.ts`,
`status-page.spec.ts` and
`simple-view.spec.ts` — in
WebKit. `./scripts/build-linux.sh --test` does not run this suite, so a
change can pass locally and still fail the CI gate.

To run it locally, with Node.js installed (CI uses Node.js 22):

```sh
npm ci
npm run build
npx playwright install --with-deps webkit
npm run test:a11y
```

`--with-deps` installs WebKit's system libraries and needs sudo. Despite
the name, `npm run test:a11y` runs all of `tests/ui/`, functional specs
included, not only the accessibility checks. Playwright starts
`npx serve dist -l 5173` itself and reuses a server already listening on
port 5173. `npm run test:a11y:headed` opens the browser window to watch a
run, and the HTML report lands in `playwright-report/`. As with the other
test logs, CI scans `playwright-report/` and `test-results/` for
credentials after the run.

Linux CI also checks hive's signed release assets end to end. Besides the
suites above, the container test run executes the ignored
`the_latest_hive_release_verifies` test in
`crates/forager-core/src/hive/hivectl/download.rs` (CI sets
`FORAGER_E2E_HIVECTL=1`; plain `./scripts/build-linux.sh --test` leaves it
out). It downloads the `hivectl-linux-<arch>` assets from hive's latest
release, for the architecture of the runner, and puts them through the same
checksum and cosign-bundle verification the first-run download uses. When
hive's latest release carries no such assets, or GitHub does not answer, the
check reports a skip rather than a failure — the same fail-closed way the
first-run screen then shows no download button.

## Finding your Forager version

The **Preferences** page shows the version Forager is running, under
**About**. The tray shows none, and the unbundled binary has no `--version`
flag. To find the version without opening the window:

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
`~/.config/hive/gh/hosts.yml`; after a restart Forager reads that file and
verifies the token with GitHub's API, so a sign-in that still works is
recognised without signing in again. [GitHub device flow](https://docs.github.com/en/apps/oauth-apps/building-oauth-apps/authorizing-oauth-apps#device-flow)

## Hive hub

Forager lists the hives on `https://hive.hivecommons.dev` unless
`FORAGER_HUB_URL` names another hub. Set it at launch to point Forager at a
different hub, such as a self-hosted one.

## The quota reserve

Forager lends the quota of your AI subscription to the hive, but keeps a
slice for you: the **quota reserve** is the percentage of the quota left
that Forager will not lend past. It defaults to **20%**, so with the
default a relay takes new tasks while more than a fifth of your quota is
left.

When you start work, Forager passes the reserve to the relay
(`hivectl relay start --quota-reserve 20`) and keeps watching the quota
reading itself. Once the quota left reaches the reserve, the task that is
running finishes, no new task starts, and work resumes after the quota
resets. The Status page shows where you stand — `58% left · stops at your
20% reserve`. When the relay reports a reserve of its own, the larger of
the two holds; and when the quota cannot be read at all, Forager refuses to
start work rather than spend quota it cannot measure.

To change the reserve, choose a share under **Keep for myself** on the
**Choose a hive** page, in **Before you start**. It is saved at once. With
0%, a relay takes tasks until none of the quota is left; the quota is still
checked, so new work then waits for the reset.

A relay that is already running keeps the reserve it was started with, and
where the two differ the larger one holds: a higher share applies to it at
once, a lower one when it is stopped and started again.

The page offers 0% to 50% in steps of ten. For another value, set
`quota_reserve_percent` (a whole number from 0
to 100; anything larger is held at 100) in Forager's settings file,
`$XDG_CONFIG_HOME/forager/settings.json` — `~/.config/forager/settings.json`
on a normal install. Under the Flatpak install the sandbox keeps its own
config, so the file is
`~/.var/app/io.github.hivecommons.Forager/config/forager/settings.json`,
and editing `~/.config/forager/settings.json` on the host does nothing.

The file must stay a complete settings file: `start_at_login` is required,
so a file holding only `quota_reserve_percent` does not load. Instead, add
the key to the file Forager wrote, or write the smallest file that loads:

```json
{
  "start_at_login": false,
  "quota_reserve_percent": 35
}
```

A file the service cannot parse is moved aside as
`settings.json.unreadable` and the defaults — including the 20% reserve —
come back, so a mistake here quietly undoes the change rather than
stopping Forager.

The file is read only when the background service starts. That service is
a separate `forager --service` process which keeps running after the
Forager window closes, and which writes the whole file back when settings
change, overwriting a hand edit — so stop the background service itself
before editing (choose "Quit Forager"; closing the window or hiding the
status icon leaves it running), then start Forager again; the new reserve
applies the next time work starts, and the page shows it.

## When Forager refuses to start work

Forager starts the relay with your [quota reserve](#the-quota-reserve) and
holds new tasks once the quota left reaches it, resuming after the reset. It
refuses to start, or stops, a relay when:

- the hive reports no version, or one below the minimum Forager supports;
- the relay does not run its tasks in a Podman, Docker or krun container;
- the quota cannot be read, or the relay cannot be held at the reserve;
- the relay ended by itself: its container exited, was killed or was stopped
  from a terminal.

The window shows the reason in each case; the
[troubleshooting page](docs/troubleshooting.md) explains what each reason
means and what to do about it.

The relay verbs Forager drives (`relay start`, `pause`, `resume`, `drain`,
`hand-back` and `stop`) landed in hive
([hivecommons/hive#24535](https://github.com/hivecommons/hive/issues/24535),
closed). They reach you with a hivectl release that includes them; an older
hivectl lacks them. Forager codes against
[the relay-control contract](docs/hive-changes/hivectl-relay-control.md) and
fails safe: with a hivectl that predates the verbs, the first-run hivectl
check fails and Start stops with "This hivectl cannot start or control relays
yet", and when the relay's quota cannot be measured it stops with
"Cannot measure quota; not starting work". A relay's first quota reading
can arrive a moment after the relay itself, so a first Start waits up to
20 seconds for it — holding the relay from new work while it waits — and
stops with that reason only when no reading comes in that time.
Run `hivectl capabilities` to see which relay verbs your hivectl has;
[What Forager needs on the host](#what-forager-needs-on-the-host) says where
to get a hivectl that has them.

## Run two or more ClankeRs with different roles

A ClankeR is a relay on your computer that works for a hive. By default a
relay takes general work. A hive can also let a relay work in one **agent
role**, such as `scanner` (works on issues) or `reviewer` (reviews pull
requests). Two relays under one GitHub login can each have their own role,
for example one scanner and one reviewer.

**What the hive's owner has to do first.** You cannot do these yourself, so
ask the owner of the hive:

1. Allow the role for your GitHub login. For `reviewer`, the owner permits
   the role for ClankeRs and grants it to your login (the hive's
   `hub.clanker_agent_roles` and `hub.clanker_agent_grants` settings), and
   your trust level on the hive has to be `trusted` or higher. For
   other roles, the role has to be one the hive lets contributors take
   (`hub.contribute_delegatable_roles`; `scanner`, `quality` and `outreach`
   are in it by default), and your trust level on the hive has to be high
   enough for it.
2. Set **Acting as** for your login to **relay decides**. If the owner has
   picked a role there instead, the hive gives that one role to every relay
   of yours, whatever each relay asks for.
3. If your grant has a limit on how many relays may run in the role
   (`max_runners`), leave room for the ones you plan to start.

**The relay Forager runs.** On the "Choose a hive" screen, under "Before you
start", type the role into **Agent role** and press Start. Leave the box
empty for general work, which is the default. Forager remembers the role for
that hive's relay and passes it to hivectl as `HIVE_AGENT_ROLE` each time it
starts the relay. The window and the tray show the role the relay asked for.

A relay that is already running keeps the role it started with, because
hivectl does not change a relay that is up. A role you save while it runs is
used the next time the relay starts. A relay Forager adopts after its
service restarts (see below) also keeps the role it started with; hivectl
does not report that role, so the window shows the role saved for the hive,
which is the one the next start asks for. The relay stops when you choose
"Stop contributing" or "Quit Forager", when you choose another hive while no
task is running, or when you log out. If Forager's background service ends
*without* stopping the relay — it crashed, or it was killed with `kill -9` — hivectl
keeps the relay going; when the service starts again it adopts that relay
and supervises it again (it does not adopt the extra named relays below).
The ordinary exits stop the relay first: Ctrl-C, logging out, or a newer
Forager window taking over. Each hands the task back and stops it. Adopting
needs hivectl's relay control verbs; with an older hivectl that lacks
them, a relay left running is neither adopted nor stopped. A relay that did
not stop when you chose "Quit anyway" is not adopted either: the next start
of Forager stops it.

**The second relay, and any after it.** On the "Choose a hive" screen, under
"Before you start", choose **Run more than one relay**. The "Your relays"
screen lists every relay of the hive with its role, state and task. Add a
relay there with its own name, role, model and effort, then press Start on
its row; Pause, Resume, Stop and Remove act on that relay alone. While it has
a task, you can let it finish the task and then stop, or hand the task back
and stop now. The name keeps the
relay's files, its container and its place on the hive apart from the
others. hivectl keeps the relay's model and effort, and Forager keeps its
role, so to change one of them, remove the relay and add it again. The quota
reserve is one setting for all your relays: they share one AI account, and
each is held at the same threshold. "Quit Forager", logging out and choosing
another hive stop every relay Forager supervises, not only the hive's own.

You can also run the others with hivectl in a terminal; a relay started
there keeps running under hivectl's own supervisor. The "Your relays" screen
lists it as "Not started by Forager", and Start there makes Forager
supervise it, in the role it already has:

```sh
# Save a second relay for a hive you have already joined in Forager.
# Use the hive's name as "Your hives" shows it, and your own model.
hivectl hives add <hive> --relay <hive>-review --backend claude --model <model>

# Start it in its role, look at it, and stop it.
HIVE_AGENT_ROLE=reviewer hivectl relay start <hive>-review
hivectl relay status <hive>-review
hivectl relay stop <hive>-review
```

Give each relay a name that no joined hive uses as its own: hivectl
resolves a hive's profile before a relay of the same name, so Forager
refuses to save, start or remove a relay named like one of your hives,
and to join a hive named like a relay it is supervising.

The hive's dashboard lists each relay with the role it actually has, which
is the place to confirm that the scanner is a scanner and the reviewer a
reviewer. hivectl's own status does not report the role.

**When the hive says no.** If the hive refuses the role, the relay does not
start and Forager says why:

| Forager says | What it means | What to do |
| --- | --- | --- |
| This hive does not let your relay take the role "<role>" | The role is not allowed for contributors on this hive. For `reviewer` the hive gives this same answer when your login has no grant, your trust level is too low, or your `max_runners` limit is reached. | Ask the owner to check steps 1 and 3 above. |
| This hive allows the role "<role>", but your GitHub login has no grant for it | The role is allowed, but not for you yet. | Ask the owner to grant the role to your login. |
| You already run as many "<role>" relays as the hive's owner allows for your login | Your grant's `max_runners` limit is reached. | Stop one relay in that role, or ask the owner to raise the limit. |
| Your trust level on this hive is too low for the role "<role>" | The role needs a higher trust level than your login has. | Ask the owner to raise it, or choose another role. |
| You chose the role "<role>", but the hive used another one instead and refused it | The owner's **Acting as** setting for your login replaces the role you chose. | Ask the owner for step 2 above. If they have done that, look for a `HIVE_AGENT_ROLE` line in `~/.config/hive/instances/<name>/contributor.env`: it wins over the role set in Forager. |
| This hive has no role "<role>" that a relay can take | The name is misspelled, or the hive does not have that role switched on. | Check the spelling, or ask the owner which roles it offers. |

In every case you can clear the Agent role box and start again for general
work. If the relay starts but shows up on the hive in a different role than
you asked for, the owner's **Acting as** setting is replacing it (step 2).
Forager reads the refusal from what hivectl prints when the start fails. If
a relay instead starts and then stops by itself, the hive's own words are in
that relay's launch log, `~/.config/hive/instances/<name>/relay-launch.log`.

Forager cannot list the roles a hive offers, because neither hivectl nor the
hive publishes that list to contributors, so the box takes a typed name. The
hive's own guides have the full picture:
[Run a hive agent role in your ClankeR](https://github.com/hivecommons/hive/blob/v6/src/docs/clanker-hive-agent-roles.md)
and
[Acting as a spoke agent role](https://github.com/hivecommons/hive/blob/v6/src/docs/contributor-relay.md#acting-as-a-spoke-agent-role).

## Seeing what Forager is doing

Once you start, the window shows the Status page: the hive, repository,
issue or pull request, how long the task has run, its progress, and Pause
and "No new tasks". Working, paused, idle and needs attention each have
their own words, colour and mark, and a screen reader hears each change.
The sidebar leads to your finished work, the hives, the preferences and the
help; the role, the isolation and the quota in words are under "Details".

"Recent work", below, has your last three finished tasks. "See all" opens the
Activity page with the last 24 hours, 7 days or 30 days, from the list the
hive keeps.

"Stop contributing", on the same page, stops the relay. It asks first: with a
task running you choose between finishing that task and handing it back to
the hive now; either way Forager then stops the relay and takes no more
tasks. The window stays open and the background service keeps running
without a relay. "Start contributing", in the place of Pause, begins again.

"Quit Forager", in the sidebar and in the tray icon's menu, ends Forager
completely. It offers the same choice for a running task, stops every
relay, and then closes the window, the tray icon and the background service.
If a relay cannot be stopped Forager does not quit; it says so and offers to
quit anyway. Closing the window is neither: the background service and the
relay keep working without it.

While Forager finishes the task first, the page and the tray icon's menu say
that it stops or quits afterwards, and "Keep contributing" on the page takes
that back. Pause is unavailable while it waits, because a paused task never
finishes. "No new tasks" is different: it keeps the relay, which waits until
you turn it off again.

After "Stop contributing" the page says "Not contributing; the relay is
stopped", and "Start contributing" takes the place of Pause. It starts the
relay again with the saved hive, AI tool, model, effort, role and share to
keep, after the same setup checks as Start on the "Choose a hive" screen.
Without a hive it is a link, "Choose a hive". "No new tasks" and "Stop
contributing" are unavailable until a relay runs again.

Where the desktop has a tray (a StatusNotifierItem host, as on KDE, or GNOME
with an AppIndicator extension), Forager shows the same states as a tray
icon, and closing the window leaves the icon running; its menu reopens the
window, hides the icon or quits Forager. If the background service connection
is lost, the tray and the window title say "Not connected": the window process starts the
service again on its own, up to five times with a growing pause between
tries, and the tray menu and the disconnected window both offer a "Restart
service" action, so recovery no longer means quitting and relaunching
Forager. Launching Forager again opens the running one's window rather than
adding a second icon. Without a tray, the window title carries the state
(`Forager — Paused`) and a desktop notification says when Forager comes to
need attention. Set `FORAGER_NO_TRAY=1` to try the no-tray behaviour on a
desktop that has one. Forager checks for a tray once, when the window
process starts.

## Logs

Both Forager processes — the window and the `--service` background process —
write diagnostic logs as daily-rotated `forager.log.<date>` files under the XDG
state dir. For a binary run from a checkout that is `~/.local/state/forager`;
the Flatpak runs both processes in its sandbox, where the state dir is the
app's own,
`~/.var/app/io.github.hivecommons.Forager/.local/state/forager`. About a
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

- [Getting started](docs/getting-started.md): what the first launch checks,
  how joining a hive works, and what you agree to before any task runs.
- [Architecture](docs/architecture.md): the window and background-service
  split, its Unix-socket protocol, reason codes and state machine.
- [Troubleshooting](docs/troubleshooting.md): what each needs-attention
  reason means and how to recover from it, plus what to attach to a bug
  report.
- [Releasing Forager](docs/releasing.md): build and verify the Flatpak bundles
  and publish tagged releases.
- [Forager on Flathub](docs/flathub.md): the from-source Flathub manifest,
  the CI check that builds it, and the submission steps.
- [Permissions](docs/permissions.md): what Forager requests beyond the
  standard app sandbox, and why.
- [Security policy](SECURITY.md): how to report vulnerabilities privately
  and what Forager treats as security-sensitive.
- [Contributing](CONTRIBUTING.md): how to build, test and submit changes,
  where to find starter issues, and where to ask for help.
- [Hive change proposals](docs/hive-changes/README.md): the changes Forager
  asked of hive — every one has landed — the contracts it codes against, and
  the fallback each replaced.
- [Code of Conduct](CODE_OF_CONDUCT.md): the standards of behavior for
  everyone taking part in Forager, and where to report problems privately.
