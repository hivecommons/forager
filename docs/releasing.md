# Releasing Forager

The [Flatpak release workflow](../.github/workflows/release.yml) runs for
`v*` tags. It first runs Linux CI, including the Rust and frontend tests,
launch checks, credential leak tests, coverage and accessibility checks.
Only after CI passes does it build and package Forager on native x86_64 and
ARM64 GitHub-hosted runners using the pinned `ci/Containerfile` image.
Both packaging jobs must pass before the workflow can create a release.

## Verify before tagging

Run the **Flatpak release** workflow manually from Actions on `main` to run
all checks and build both bundles without publishing a GitHub release.
Download the two artifacts and verify the checksums. On each native Linux
desktop, install the matching bundle and test the app, including the
keyboard-only and screen-reader checks and the permissions documented in
[permissions.md](permissions.md).

To build the same package locally on an x86_64 or ARM64 Linux host with
Docker, run `CONTAINER_ENGINE=docker ./scripts/build-linux.sh --flatpak`.
The packaging step runs Flatpak Builder in a privileged container so that
its nested sandbox can start. CI does this on disposable GitHub-hosted
machines. The GNOME runtime supplies WebKitGTK 4.1; the tray libraries come
from the pinned Debian image. The script writes the bundle and checksum to
`target/flatpak-release/`.

## Cut a release

After the release changes are merged to `main` and manual checks pass, choose
an unused version tag. For a test release, use a pre-release suffix such as
`v0.1.0-test.1` (the workflow marks tags with a hyphen as pre-releases).

The tag's version, without the leading `v` and any `-suffix`, must equal the
version in `Cargo.toml` (`[workspace.package]`), `package.json` and the first
`<release>` in `flatpak/io.github.hivecommons.Forager.metainfo.xml`. Bump all
three in one pull request before tagging; the workflow refuses to publish
otherwise.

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

The bundle refers to Flathub for its runtime. Flathub submission and the
first production release are separate maintainer tasks; see
[flathub.md](flathub.md) for the manifest, the CI check that keeps it
buildable from source, and the submission steps.

## Handle a failed release

Never delete, move or reuse a release tag, and never overwrite an existing
release's assets. A rerun cannot publish over an existing GitHub release.
If a tagged build fails, fix the problem on `main` and cut a fresh version
or test tag. Both architectures must have a passing run and complete assets
before publishing.

If a published version is faulty, mark it as a pre-release with a warning
and direct users to the previous good release. Keep the previous bundles and
checksums available for downgrade. Fix forward with a new patch version.

Also add the faulty version to
[`known-bad-versions`](../known-bad-versions) in the repository root and
merge that to `main`. The app's daily update check reads that file and
tells contributors running a listed version that it has a known problem
and to install the latest release — which, once the faulty release is a
pre-release, is the previous good version, and after the fix forward is
the patch. This is how the rollback reaches installed users who never
open the releases page: the update check only ever advertises strictly
newer versions, so without the list it cannot tell them their version
was withdrawn. Leave listed versions in place; the notice points at the
latest release, so it stays correct as new releases are published.
