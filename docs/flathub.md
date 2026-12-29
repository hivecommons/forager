# Forager on Flathub

**Forager is not on Flathub, and nothing has been submitted.** It is not ready
for general use. This page is for maintainers, for when it is.

**The supported install source today is the hivecommons Homebrew tap**
([README](../README.md#install)). Each release proposes itself to the tap; see
[releasing.md](releasing.md#the-homebrew-tap). Flathub is a later step, which
the owner does by hand and nothing else waits for.

The spike
([docs/spikes/flatpak-host-access.md](spikes/flatpak-host-access.md)) chose
Flathub, with the tap as the fallback, and the owner confirmed that choice on
issue #137 on 2026-12-21. Flathub's rules then turned out not to let an AI tool
or agent write or open the submission, so on 2026-12-29 the direction on #137
became to use the tap now.

This page covers what lives in the repository, how CI keeps it honest, and
the exact steps for the first submission and for every later release. The
submission itself is a maintainer's work, done by hand: Flathub does not
let AI tools or agents open or write a submission (see
[Flathub's rules to settle before submitting](#flathubs-rules-to-settle-before-submitting)).

## Why a second manifest

`flatpak/io.github.hivecommons.Forager.yml` packages the release binary that
`scripts/package-flatpak.sh` builds in the pinned Debian image. That is what
the GitHub-release bundles use, and testing those bundles stays on #23.

Flathub does not accept prebuilt binaries: it compiles every application
from source, with no network access during the build. So
`flatpak/flathub/io.github.hivecommons.Forager.json` is a separate,
Flathub-shaped manifest that:

- builds the frontend with the Node 24 SDK extension and the Rust workspace
  with the rust-stable SDK extension, both offline from vendored sources;
- compiles the tray-icon stack (libdbusmenu, ayatana-ido,
  libayatana-indicator, libayatana-appindicator) from source through the
  vendored `shared-modules/` copy, instead of shipping the Debian libraries
  the release bundle carries — the GNOME runtime includes none of them and
  Flathub does not accept prebuilt system libraries;
- asks for the same host-reaching grants as the release manifest. The
  render step refuses to produce a Flathub manifest whose `talk-name`,
  `own-name` or `filesystem` grants drift from the release manifest, so
  [permissions.md](permissions.md) keeps covering both, except the
  `org.freedesktop.portal.*` bus names: portals need no grant and Flathub's
  linter rejects one (`finish-args-portal-talk-name`). `--share=ipc` is
  added for X11 shared memory, which Flathub's linter requires alongside
  `--socket=fallback-x11`.

`appstream-compose` is off here only because the pinned image's
flatpak-builder (1.2.3) runs a tool of that name from the SDK, and the GNOME
SDK ships none. The manifest that is submitted must leave the key out. Newer
flatpak-builder versions, such as 1.4.4, use the build host's
`appstreamcli compose`, and Flathub needs the result: it is the name, icon and
description on the app's page, and Flathub's linter rejects a build without it
(`appstream-missing-appinfo-file`). The release bundle gets the same data from
`scripts/package-flatpak.sh`.

## The pieces

- `flatpak/flathub/io.github.hivecommons.Forager.json` — the canonical
  manifest. The `commit` field of the app source is a placeholder;
  `scripts/update-flathub-manifest.sh` fills it in. The file cannot be
  built as-is on purpose.
- `flatpak/flathub/shared-modules/` — the Flathub-maintained tray-icon
  modules, pinned to one
  [flathub/shared-modules](https://github.com/flathub/shared-modules)
  commit (see the README there).
- `scripts/update-flathub-manifest.sh` — renders the manifest and its
  vendored sources into `target/flathub/`: the manifest with the app source
  filled in, the lockfiles turned into `cargo-sources.json` and
  `node-sources.json` by the
  pinned [flatpak-builder-tools](https://github.com/flatpak/flatpak-builder-tools)
  generators, and the shared modules. The render is what CI builds and a
  reference for the hand-written submission, not the submission (see
  [Flathub's rules to settle before submitting](#flathubs-rules-to-settle-before-submitting)).
  `--from-checkout` uses the current HEAD; `<tag>` uses a release tag and
  that tag's lockfiles.
- `scripts/check-flathub-manifest.sh` — builds the rendered manifest with
  flatpak-builder inside the pinned image and verifies the installed files
  and library dependencies. Run through `scripts/build-linux.sh --flathub`.

The Playwright browsers are left out of the npm sources: they belong to the
test suites, not the packaged app.

## What CI does

The [Flathub manifest check](../.github/workflows/flathub-check.yml)
workflow runs on pull requests that touch the manifest, the metainfo, the
scripts, the lockfiles or the container image, and once a week on `main`
(it can also be started by hand from Actions). It renders the manifest from
the current checkout, lints it with Flathub's own `flatpak-builder-lint`,
validates the metainfo with `appstreamcli` (offline, so it does not check
that the links resolve), and builds the manifest from source in the pinned
container. A green run means this repository's manifest — the reference
the hand-written submission follows — compiles Forager from source.

## Flathub's rules to settle before submitting

Flathub's [requirements](https://docs.flathub.org/docs/for-app-authors/requirements)
change. Read them again before a submission. As read on 2026-12-28, four of
them bear on Forager, and reviewers decide each case by case:

- **Generative AI policy.** "Flathub manifests must not contain AI-generated
  or AI-assisted content. Disclosure does not exempt manifests from this
  restriction." "AI tools or agents must not open or automate Flathub
  submission pull requests, or generate their commit messages, descriptions,
  review comments, or replies." Submitters must also disclose AI-generated
  code, documentation and packaging in the application, with the affected
  parts and the approximate extent, and reviewers may reject on that extent
  alone. Most of Forager, and
  `flatpak/flathub/io.github.hivecommons.Forager.json` with its scripts, was
  written with AI tools. So the manifest in this repository cannot be
  submitted as it is: a person writes the manifest that is submitted, opens
  the pull request, writes its text and answers the reviewers, and discloses
  how Forager is written. The manifest here remains what CI builds, to show
  that Forager compiles from source the way Flathub builds.
- **Development history.** "Applications that have only existed for a very
  short period of time will generally not be accepted", and submissions must
  show "a sustained commit history and standard release practices such as
  tagged versions". This repository started on 2026-12-16.
- **Host-dependent applications.** "Applications that rely on host components
  or complicated post installation setups for core functionality will not be
  accepted", with exceptions case by case. Forager runs `hivectl` and Podman
  or Docker on the host. If the user has steps to do after installing, the
  metainfo description must say so or link them.
- **Runtime.** The runtime "must be the latest version at that time of
  submission". Both manifests name one GNOME runtime version; raise it when
  Flathub has a newer one.

If Flathub does not accept Forager, the Homebrew tap stays the install source.

## First submission (maintainer)

Requirements are on Flathub's
[submission page](https://docs.flathub.org/docs/for-app-authors/submission).
In short:

1. Have a passing release on `main` (`v0.1.0` or later; #23's reference
   desktop testing should be done first).
2. Make the metainfo's links resolve. Flathub requires graphical
   applications to carry at least one working screenshot, and reviewers
   click the URLs. The homepage, bugtracker and help URLs point at this
   repository; the screenshot is linked from the release tag, at
   `https://raw.githubusercontent.com/hivecommons/forager/v0.1.0/flatpak/screenshots/simple-view.png`,
   so the committed `flatpak/screenshots/simple-view.png` must be inside
   the tagged tree — an image in a git repository must be linked from a
   tag or a commit, not a branch. The file is in the repository, so any
   tag cut from `main` carries it. If the Simple View has changed since it
   was captured, refresh it before tagging with the
   [Screenshot capture](../.github/workflows/screenshot.yml) workflow (or
   `npm run build && node scripts/capture-screenshot.mjs` locally): it
   renders the Simple View in headless WebKit with the scripted running
   task of the test suite, so it needs no hive or relay. Take
   `simple-view.png` from the workflow artifact and commit it at that
   path. Once the tag is pushed, confirm every `<url>` and the screenshot
   link in
   [the metainfo](../flatpak/io.github.hivecommons.Forager.metainfo.xml)
   resolve before going further. The metainfo's description also lists
   what the host needs — a container runtime, `hivectl`, a GitHub account
   and an AI tool — because the host-dependency rule above requires
   post-install steps to be named there. Check that the list still matches
   [What Forager needs on the host](using-forager.md#what-forager-needs-on-the-host).
3. Render this repository's manifest from that tag, as a reference for the
   hand-written submission. The render fills in the tag's commit and
   regenerates the vendored sources from that tag's lockfiles; it builds
   nothing, and CI's build check runs on pull requests and `main`, never
   against a tag:

   ```sh
   git fetch --tags
   ./scripts/update-flathub-manifest.sh v0.1.0
   ```

   `target/flathub/` is not the submission. The rendered manifest comes from
   AI-written files and scripts, so under Flathub's
   [generative AI policy](#flathubs-rules-to-settle-before-submitting) it
   cannot be submitted or copied into the submission. Use it only to
   check what the build needs.
4. Write the submitted manifest by hand, in a fresh directory, pinned to the
   tag's commit. Generate its `cargo-sources.json` and `node-sources.json`
   yourself with the
   [flatpak-builder-tools](https://github.com/flatpak/flatpak-builder-tools)
   generators, at the commit `scripts/update-flathub-manifest.sh` pins,
   from the tag's lockfiles, and take the tray-icon modules from
   [flathub/shared-modules](https://github.com/flathub/shared-modules) at
   the commit the vendored copy pins, re-applying its local CMake change
   (see [that copy's README](../flatpak/flathub/shared-modules/README.md)).
   Keep its `talk-name`, `own-name` and `filesystem` grants identical to the
   release manifest, with the same exceptions as the render (the portal
   bus names dropped and `--share=ipc` added, see
   [Why a second manifest](#why-a-second-manifest)), so
   [permissions.md](permissions.md) still describes them. Leave out the
   render's `appstream-compose: false`, for the reason given in that same
   section. Build and install it locally once, from that directory, with
   [org.flatpak.Builder](https://flathub.org/apps/org.flatpak.Builder), run
   `flatpak-builder-lint` on it, and run the app:
   `flatpak run io.github.hivecommons.Forager`.
5. Fork [flathub/flathub](https://github.com/flathub/flathub) (leaving
   "Copy the master branch only" unchecked), branch off its `new-pr`
   branch, copy in the manifest you wrote and the files it references, and
   open a pull request against the `new-pr` base branch titled
   `Add io.github.hivecommons.Forager`. Write the commit message and the
   pull request text yourself, and disclose there how Forager is written.
6. In the PR body, justify the permissions — Flathub reviews them
   separately. Point at [permissions.md](permissions.md) and the spike; the
   `--talk-name=org.freedesktop.Flatpak` grant for spawning `hivectl` on
   the host is the one to explain in full.
7. Answer reviewer feedback without closing the PR. `bot, build` as a PR
   comment triggers a test build. Once accepted, the manifest is merged
   into a new `flathub/io.github.hivecommons.Forager` repository and you
   receive a write-access invitation (accept within a week; GitHub 2FA
   required).

The app appears on Flathub after the first official build is published,
usually within a couple of hours of the merge.

## Updating an existing app (per release)

Updates are pull requests on the `flathub/io.github.hivecommons.Forager`
repository, not the `new-pr` flow, and fall under the same AI policy: a
person writes the change, its commit message and its text. Render this
repository's manifest for the new tag first, as a reference:

```sh
git fetch --tags
./scripts/update-flathub-manifest.sh v0.1.1
```

then update the hand-written manifest in a checkout of that repository by
hand — the new tag and commit, regenerated `cargo-sources.json` and
`node-sources.json` — using the rendered `target/flathub/` only as a reference,
and open the pull request. The metainfo's `<releases>` entry for
the new version goes in the same Forager release pull request that bumps
the version everywhere else (see [releasing.md](releasing.md)).

The screenshot needs no per-release change: it shows the Simple View, not a
version. When the Simple View itself changes, re-run the capture, commit the
new `flatpak/screenshots/simple-view.png`, and repoint the metainfo's
screenshot URL at the release tag that first carries the new file — the URL
must always name a tag whose tree contains the image it links.

## Done when

The Flathub step is done when Forager installs from
Flathub on Bluefin, the current Ubuntu LTS and the current Fedora
Workstation without a terminal, and an update published on Flathub arrives
through the software store. Until then, the Homebrew tap is the supported
install source.
