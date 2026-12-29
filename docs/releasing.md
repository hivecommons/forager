# Releasing Forager

The [Flatpak release workflow](../.github/workflows/release.yml) runs for
`v*` tags. It first runs Linux CI, including the Rust and frontend tests,
launch checks, credential leak tests, coverage and accessibility checks.
Only after CI passes does it build and package Forager on native x86_64 and
ARM64 GitHub-hosted runners using the pinned `ci/Containerfile` image.
Both packaging jobs must pass before the workflow can create a release.

Each packaging job also installs the bundle it just built and launches the
app on a virtual display on the same runner
([`scripts/flatpak-launch-test.sh`](../scripts/flatpak-launch-test.sh)):
the install and the launch — the app stays up and its background service
starts and stops — must pass before the bundle is uploaded, so a bundle
that cannot install or start fails the release before any asset is
published. The [Flatpak packaging check](../.github/workflows/flatpak-check.yml)
runs the same test on pull requests that change the packaging, and on
every push to `main`.

## Test bundles of main

On a push to `main`, a scheduled run or a manual run, the Flatpak packaging
check keeps the x86_64 bundle it built, installed and launched as a workflow
artifact named `flatpak-x86_64`, so the current `main` can be installed for
testing without cutting a release. Pull request runs keep nothing.
[Testing Forager](testing.md) is the guide for testers, with a script that
does the steps below.
Downloading an artifact needs a GitHub sign-in, and artifacts expire (after
90 days by default). With the GitHub CLI:

```sh
run=$(gh run list -R hivecommons/forager --workflow flatpak-check.yml \
  --branch main --event push --status success --limit 1 \
  --json databaseId --jq '.[0].databaseId')
gh run download "$run" -R hivecommons/forager -n flatpak-x86_64
sha256sum --check Forager-x86_64.flatpak.sha256
flatpak install --user ./Forager-x86_64.flatpak
```

Every unreleased bundle reports the same version, so when reporting a bug
name the commit the run built: `gh run view "$run" -R hivecommons/forager
--json headSha`. Before installing over a Forager that is running, stop it
(`flatpak kill io.github.hivecommons.Forager`, after its task has finished
or been handed back): its background service outlives the window and would
otherwise go on running the older build, as described under
[Verify before tagging](#verify-before-tagging). These bundles are for
testing; an ARM64 bundle is built only by the Flatpak release workflow.

## Verify before tagging

Run the **Flatpak release** workflow manually from Actions on `main` to run
all checks and build both bundles without publishing a GitHub release.
Download the two artifacts and verify the checksums. On each native Linux
desktop, install the matching bundle and test the app. The workflow has
already proved that each bundle installs and starts, so focus on the
keyboard-only and screen-reader checks and the permissions documented in
[permissions.md](permissions.md).

Upgrade over a running service as well. With the previous version's window
closed on a desktop without a StatusNotifierItem host, its background
service stays behind (its socket is `$XDG_RUNTIME_DIR/forager/socket`).
Install the new bundle over it and start Forager: the new window must replace
that older service, which hands any running task back first, and connect. The
Status page then says that your relay has not started again if one ran.

To build the same package locally on an x86_64 or ARM64 Linux host with
Docker, run `CONTAINER_ENGINE=docker ./scripts/build-linux.sh --flatpak`.
The packaging step runs Flatpak Builder in a privileged container so that
its nested sandbox can start. CI does this on disposable GitHub-hosted
machines. The GNOME runtime supplies WebKitGTK 4.1; the tray libraries come
from the pinned Debian image. The script writes the bundle and checksum to
`target/flatpak-release/`.

### The reference desktop check

The [Reference desktop check](../.github/workflows/desktop-check.yml)
workflow does the part of that test that needs nobody at the screen. Start it
by hand from Actions, with a release tag, or with no tag for the newest
bundle of `main`. It starts three virtual machines on the runner, each with
its own kernel and a GNOME session of a logged-in user: Fedora with the
Workstation package set, the current Ubuntu LTS desktop with Flatpak set up
as [Flathub's page for Ubuntu](https://flathub.org/setup/Ubuntu) says, and
the published Bluefin image. On each one it:

- checks the bundle against its `.sha256`;
- opens the bundle file as a double click does, and presses the software
  center's buttons through the accessibility interface, typing the user's
  password when the desktop asks for it;
- starts Forager from its desktop entry and waits for the window and the
  background service;
- looks for the tray icon, where the desktop shows tray icons;
- runs a command on the host from inside the sandbox, the way Forager runs
  `hivectl`;
- starts Forager a second time, stops it and starts it again;
- where the desktop ships Homebrew, installs Forager from the
  [Homebrew tap](#the-homebrew-tap), starts it and uninstalls it. Of the three
  that is Bluefin only; Fedora and Ubuntu report this step as skipped. It
  installs the release the tap pins, not the bundle under test.

Each job's summary lists what was seen, and its artifact holds screenshots of
the machine's screen at every step, the app's log and what the accessibility
interface read. Look at the screenshots: a check that passed says a process
runs, the picture says what the window shows.

The check does not sign in to GitHub or to an AI tool, join a hive, run a
task, or use Pause, Resume, No new tasks and Quit Forager: those need an
account and a person. The machines are not installed from the desktops'
own installers, have no graphics card, and log the user in automatically.
So a person still does those steps on a desktop, once for each release.

## Cut a release

After the release changes are merged to `main` and manual checks pass, choose
an unused version tag. For a test release, use a pre-release suffix such as
`v0.1.0-test.1` (the workflow marks tags with a hyphen as pre-releases).

The tag's version, without the leading `v` and any `-suffix`, must equal the
version in `Cargo.toml` (`[workspace.package]`), `package.json` and the first
`<release>` in `flatpak/io.github.hivecommons.Forager.metainfo.xml`. Bump all
three in one pull request before tagging; the workflow refuses to publish
otherwise.

Set the `date` of each new metainfo `<release>` entry to the day that version is
published, in the same pull request as the version and the description. Software
centers show it as the release's date, and no check verifies it. If the tag
slips to another day, or a final release reuses the entry of an earlier test
release, correct the date on `main` before tagging.

Each new metainfo `<release>` entry must also carry a short, user-facing
description of what changed in that version, written in the same pull request.
Software centers such as GNOME Software render that description as the app's
"What's New", and it is the only channel through which release notes reach
people installing or updating Forager. Write it in plain words for the person
applying the update — name the visible changes such as new features, fixes and
behaviour differences — and leave out internal milestone terms (spike, gate, CI
details) and commit-level detail. A sentence or two is enough; an entry without
a description ships an empty "What's New". Put the text in `<p>` (or
`<ul>`/`<ol>`) elements inside `<description>`: AppStream does not allow bare
text there.

For the metainfo's screenshot link to resolve, the tagged tree must also
contain `flatpak/screenshots/simple-view.png`: the metainfo links it from
the release tag. The file is in the repository; if the Simple View has
changed since it was captured, refresh it before tagging. Run the
[Screenshot capture](../.github/workflows/screenshot.yml) workflow and take
`simple-view.png` from its artifact, or run
`npm run build && node scripts/capture-screenshot.mjs`. Commit the file at that
path, and point the metainfo's screenshot link at the release tag that first
carries it: the link must always name a tag whose tree contains the image.

```sh
git switch main
git pull --ff-only
git tag -a v0.1.0-test.1 -m 'Forager test release'
git push origin v0.1.0-test.1
```

Once the workflow succeeds, the GitHub release contains four assets:

- `Forager-x86_64.flatpak` and `Forager-x86_64.flatpak.sha256`
- `Forager-aarch64.flatpak` and `Forager-aarch64.flatpak.sha256`

Download the pair for the architecture shown by `uname -m`, then verify and
install it (example for ARM64):

```sh
sha256sum --check Forager-aarch64.flatpak.sha256
flatpak install --user ./Forager-aarch64.flatpak
flatpak run io.github.hivecommons.Forager
```

Most people install through the Homebrew tap, as the [README](../README.md)
says. With the first release that is meant for everybody, take out the lines
there and at the start of [Testing Forager](testing.md) that say Forager is not
ready.

People get Forager's Flatpak from this repository's releases, directly or
through the Homebrew tap. Only its GNOME runtime comes from Flathub: Forager
itself will not be submitted to Flathub.

### The Homebrew tap

The supported way to install Forager is the `forager` cask of the
[hivecommons tap](https://github.com/hivecommons/homebrew-hive), which hands
the released bundle to Flatpak. After publishing, the release workflow runs
[`scripts/bump-tap.sh`](../scripts/bump-tap.sh). It pins the cask to the new
tag and its checksums and pushes that as the branch `forager-<tag>` to the tap,
with the deploy key in the secret `HOMEBREW_TAP_DEPLOY_KEY`. The tap then opens
the pull request, and its CI installs and starts the new version on x86_64 and
ARM64. People get the version with `brew upgrade` once that pull request is
merged.

Pre-release tags are proposed too, until the cask pins a final release. After
that they are not, so that `brew upgrade` never moves anyone from a final
release to a test release.

If the job fails, run it again: it changes nothing that is already there. The
steps by hand are in the tap's
[Formula/README.md](https://github.com/hivecommons/homebrew-hive/blob/main/Formula/README.md#bumping-the-forager-cask).

The tap's pull request, its CI and its merge all happen outside this
repository, so a failed tap job or a pull request that is never merged would
leave `brew upgrade` serving the previous version with nothing here showing
it. The daily [Homebrew tap check](../.github/workflows/tap-check.yml) closes
that gap: it reads the version the cask pins and the published releases, and
fails when the tap has been serving an older version than the newest release
it should carry for more than 48 hours, the time the tap's pull request needs
for its CI and its merge. If the tap is still behind, check whether the tap
job failed or the tap's pull request is stuck. When the check fails, it opens
a **Homebrew tap check failed** issue in this repository or updates the open
one with a link to the failed run and, if the tap is behind, both versions, or,
if the cask pins a withdrawn version, that version.

## Handle a failed release

Never delete, move or reuse a release tag, and never overwrite an existing
release's assets. A rerun cannot publish over an existing GitHub release.
If a tagged build fails, fix the problem on `main` and cut a fresh version
or test tag. Both architectures must have a passing run and complete assets
before publishing.

If a published version is faulty, mark it as a pre-release with a warning
and direct users to the previous good release. Keep the previous bundles and
checksums available for downgrade, and link the warning to
[the downgrade steps](troubleshooting.md#forager--has-a-known-problem): the
help inside an already installed version may not carry them. Fix forward with
a new patch version.

Marking the release a pre-release is not enough on its own: the app's daily
update check only ever advertises strictly newer versions, so contributors
running the faulty version would hear nothing from it. Add the version to
[`known-bad-releases.json`](../known-bad-releases.json) at the repository
root in the same change:

```json
{
  "schema": 1,
  "known_bad": [
    { "version": "0.2.1", "install": "0.2.0" }
  ]
}
```

Installed apps fetch that file from the default branch at startup and once
a day, sending no credentials and following no redirects, and when the
running version is on the list every status surface says so — the window's
Status page, the tray line and the window title — naming the `install`
version to go back to, and a desktop notification raises the warning once,
when a check first hears of the withdrawal, so contributors with the window
closed learn of it too. A running app drops the warning at its next check
once its version is no longer listed, so an entry added by mistake can be
taken back. Once the fix-forward release is out, point the
entry's `install` at it; running apps on the withdrawn version raise the
notification again, because it names a different version to install.
Keep `schema` at `1`: a build that meets a schema
it does not know ignores the list rather than guessing, so a newer schema
would silently reach no one, and would also clear a warning a running app
already shows. A missing file clears it too; a check that fails leaves it as
it is. Remove the entry only when no install base can
plausibly remain on the version.

Installed apps skip what they cannot read without saying so, so CI tests the
committed file: it must be schema `1`, every entry must name a `version` and
an `install` that are versions, no version may be listed twice, and no
`install` may be a version the list withdraws. When a second release is
withdrawn, also repoint any entry that sends people to it.

A test tag such as `v0.2.0-test.1` builds as `0.2.0`, the same version the
final `v0.2.0` reports, and the list ignores a suffix. Listing a faulty test
release, with or without its suffix, therefore also withdraws the final one.
Leave it off the list, say on the release and to its testers that it is faulty,
and release the fix under a higher version: an app running the test build is
never told about a final release with the same number.

Withdraw the version from the Homebrew tap in the same change: revert the
cask's bump there in a pull request, so that new installs get the previous good
version. The daily [Homebrew tap check](../.github/workflows/tap-check.yml)
watches this direction too: it fails while the cask pins a version on the list,
once the list has named it for more than 48 hours. It reads only the list, so
marking the release a pre-release does not by itself set it off.
