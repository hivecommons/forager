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
- starts Forager a second time, stops it and starts it again.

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
the next number. A version is numbered by year, month and count, such as
`2027.1.0`: the year and month are those of the day the build is published,
and the count is how many builds were already published that month, starting
at 0 for the first one. Every published build has a number of its own, test
builds too: a test build such as `v2027.1.0-rc` takes `2027.1.0`, and the
full release after it takes the next count, `v2027.1.1`. The part after the
hyphen only marks a test build (the workflow marks tags with a hyphen as
pre-releases).

The version on `main` is the number of the next build to be published. Bump
all three in one pull request before tagging, and if the build is published
in another month than the number says, correct the number on `main` before
tagging it. The tag's version, without the leading `v` and any `-suffix`,
must equal the version in `Cargo.toml` (`[workspace.package]`),
`package.json` and the first `<release>` in
`flatpak/io.github.hivecommons.Forager.metainfo.xml`; the workflow refuses to
publish otherwise, and also refuses a number that is not a year, a month and
a count, such as one with a leading zero in the month.

Set the `date` of each new metainfo `<release>` entry to the day that version is
published, in the same pull request as the version and the description. Software
centers show it as the release's date, and no check verifies it. If the tag
slips to another day, or a final release reuses the entry of an earlier test
release, correct the date on `main` before tagging.

Update the "Supported versions" section of [`SECURITY.md`](../SECURITY.md) in
the same pull request, so it names the tag you are about to cut as the newest
tagged release, with its publication date. A security reporter reads it to
learn which release is supported, and no check verifies it.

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
The release workflow's `version` job enforces this:
`scripts/check-release-version.sh` fails the release when the link names a
tag that does not exist or whose tree lacks the image. The link may name the
tag being released only when that tree contains the image.

```sh
git switch main
git pull --ff-only
git tag -a v2027.1.0-rc -m 'Forager test release'
git push origin v2027.1.0-rc
```

Once the workflow succeeds, the GitHub release contains thirteen assets:

- `Forager-x86_64.flatpak` and `Forager-x86_64.flatpak.sha256`
- `Forager-aarch64.flatpak` and `Forager-aarch64.flatpak.sha256`
- `forager-web-x86_64`, `forager-web-x86_64.sha256` and `forager-web-x86_64.sigstore.json`
- `forager-web-aarch64`, `forager-web-aarch64.sha256` and `forager-web-aarch64.sigstore.json`
- `install.sh`, `install.sh.sha256` and `install.sh.sigstore.json`

To try the Flatpak, download its pair for the architecture shown by `uname -m`, then verify and
install it (example for ARM64):

```sh
sha256sum --check Forager-aarch64.flatpak.sha256
flatpak install --user ./Forager-aarch64.flatpak
flatpak run io.github.hivecommons.Forager
```

`scripts/install.sh`, the installer behind the [README](../README.md)'s
install steps, fetches the `forager-web` file for its architecture. The
`program` job of Linux CI, which this workflow runs first, builds both files
and starts each one, and the release publishes those same files. The
installer takes them from the latest release that is not a pre-release, so a
test tag changes nothing for it. Until the first such release, every install
stops at "could not download", and the README says there is no release for
general use yet and leads testers to [Testing Forager](testing.md).

The README's command fetches `install.sh` itself from the latest release
too, never from `main`: whoever can change `main` could otherwise run code
as everyone who installs, before any checksum or signature is checked. The
`publish` job takes the script from the tagged commit and signs it beside
the program files, so a change to `scripts/install.sh` reaches users only
with the next release. Until the first full release the README's command
has no script to fetch either; [Testing Forager](testing.md) fetches the
script at the test release's tag.

The installer also needs a keyless cosign bundle (`.sigstore.json`) beside
each file, and refuses a program without a valid one. The `publish` job of
`release.yml` signs both program files before it creates the release, so the
first `forager-web` asset ever published already carries its bundle. The job
has `id-token: write` next to `contents: write`, and signing happens in
`release.yml` itself because the installer accepts only that workflow file at
a version tag; a reusable workflow in another file would not do. For each
file, with cosign 3:

```sh
cosign sign-blob --yes --bundle "$file.sigstore.json" "$file"
```

People get Forager's Flatpak from this repository's
[releases](https://github.com/hivecommons/forager/releases). Only its GNOME
runtime comes from Flathub: Forager itself will not be submitted to Flathub.

## Handle a failed release

Never delete, move or reuse a release tag, and never overwrite an existing
release's assets. A rerun cannot publish over an existing GitHub release.
If a tagged build fails, fix the problem on `main` and cut the next number,
with a test suffix for a test build. Both architectures must have a passing
run and complete assets before publishing.

If a published version is faulty, mark it as a pre-release with a warning
and direct users to the previous good release. Keep the previous bundles and
checksums available for downgrade, and link the warning to
[the downgrade steps](troubleshooting.md#forager--has-a-known-problem): the
help inside an already installed version may not carry them. Fix forward with
the next number.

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
closed learn of it too. `scripts/install.sh` reads the same list before
installing: when the latest release is on it, the install stops and says
which version to install instead, and a list the installer cannot fetch or
read is skipped without saying so, like a running app's check.

A running app drops the warning at its next check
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

Every build has a number of its own, so a test build such as `v2027.1.0-rc`
and the full release `v2027.1.1` that follows it are different versions, and
listing a faulty test release withdraws only that test build: an app running
it is told about the next full release by its own number. The list still
ignores a suffix, so name the test build with or without it as you like.

There is no install channel outside this repository to take the release back
from: people install from the releases page, so the marked release with its
warning, and the list above, are the whole of a withdrawal.
