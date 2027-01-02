# Releasing Forager

The [release workflow](../.github/workflows/release.yml) runs Linux CI for
each version tag and publishes the signed program and installer. To check a
candidate before tagging, run the workflow manually on `main`. The
`forager-web-x86_64` and `forager-web-aarch64` build artifacts contain the
programs and checksums for hands-on testing. Verify the checksum before
running an artifact, and quit any running Forager first.

On each architecture, open the program from a desktop session, verify that
the default browser opens, join a test hive, and check pause, stop and quit.
For the public installation procedure, see [Testing Forager](testing.md).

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
both manifests in one pull request before tagging, and if the build is published
in another month than the number says, correct the number on `main` before
tagging it. The tag's version, without the leading `v` and any `-suffix`,
must equal the version in `Cargo.toml` (`[workspace.package]`),
`package.json`; the workflow refuses to
publish otherwise, and also refuses a number that is not a year, a month and
a count, such as one with a leading zero in the month. It refuses a number
that another tag already carries too, however different the suffix, so the
full release after `v2027.1.0-rc` is `v2027.1.1`, not `v2027.1.0`: a full
release numbered like a published test build compares equal to it, and the
daily update check, which only advertises strictly newer versions, would
never offer the release to anyone on the test build. The taken numbers come
from the origin's tag list, and a check that cannot list it refuses the tag
rather than guess.

Update the "Supported versions" section of [`SECURITY.md`](../SECURITY.md) in
the same pull request, so it names the tag you are about to cut as the newest
tagged release, with its publication date. A security reporter reads it to
learn which release is supported, and no check verifies it.

Write the user-facing changes in the GitHub release notes.

```sh
git switch main
git pull --ff-only
git tag -a v2027.1.0-rc -m 'Forager test release'
git push origin v2027.1.0-rc
```

Once the workflow succeeds, the GitHub release contains nine assets:

- `forager-web-x86_64`, `forager-web-x86_64.sha256` and `forager-web-x86_64.sigstore.json`
- `forager-web-aarch64`, `forager-web-aarch64.sha256` and `forager-web-aarch64.sigstore.json`
- `install.sh`, `install.sh.sha256` and `install.sh.sigstore.json`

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

## Handle a failed release

Never delete, move or reuse a release tag, and never overwrite an existing
release's assets. A rerun cannot publish over an existing GitHub release.
If a tagged build fails, fix the problem on `main` and cut the next number,
with a test suffix for a test build. Both architectures must have a passing
run and complete assets before publishing.

If a published version is faulty, mark it as a pre-release with a warning
and direct users to the previous good release. Keep the previous program files and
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
running version is on the list the Status page names the version to install.
A desktop notification raises the warning when the check first hears of the
withdrawal, even with every tab closed. `scripts/install.sh` reads the same list before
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
