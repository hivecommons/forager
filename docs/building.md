# Building Forager

With Podman or Docker installed, run this from the checkout:

```sh
./scripts/build-linux.sh
```

The script builds the image defined in `ci/Containerfile` and uses it to
compile the TypeScript frontend and Forager. It prefers Podman when available.
Set `CONTAINER_ENGINE=docker` to select Docker explicitly. Add `--test` to run
the Rust workspace and frontend tests. The standalone program goes in
`target/web-release/`.

Before the build, `--test` and `--coverage` run `scripts/check-file-size.sh`, which
counts the non-test lines of the tracked `.rs` and `.ts` files. The build fails if any
file that has more than 800, or, for the files listed in
`scripts/file-size-baseline.txt`, more than the number there. When you split
a listed file, lower or remove its entry in the same pull request; do not
raise one.

Use `./scripts/build-linux.sh --coverage` to run the same checks and write
Rust workspace coverage to `target/lcov.info`. Linux CI collects this
report on x86_64 and saves it as the `rust-lcov` artifact of the
Linux CI run, for pull requests and for `main`. Download it from the run's
summary page under Artifacts.

## Keeping what the container downloads and compiles

The container run throws its cargo home away, so every run downloads and
compiles the whole dependency tree again. Set `FORAGER_CARGO_CACHE` to a
directory to keep both between runs: the script mounts the directory's
`cargo-home` as the container's cargo home and its `target` as the cargo
target directory. Linux CI restores one there with a GitHub Actions cache
keyed on `Cargo.lock` and `ci/Containerfile` (#994), so a pull request that
changes neither reuses the dependency tree of the run before it. After a
test run the script also removes the workspace's own crates from the cached
target directory, because the commit they are built from changes on every
run and they are rebuilt anyway. Keep the directory outside the checkout,
and on one machine: what is cached is compiled for one architecture.

## The program for the browser

`./scripts/build-linux.sh` builds [Forager](browser.md) as one program file. The feature
`embed-ui` of `forager-web` puts the built pages into the program. The script
writes `forager-web-<arch>` and its `.sha256` file to `target/web-release/`,
under the names `scripts/install.sh` fetches, and fails when the program
needs any library besides the C library and libgcc.

`scripts/web-launch-test.sh` then starts that file on its own, in an empty
folder with a throwaway home, and checks that it serves its pages, refuses a
request without its secret, opens a second tab instead of a second Forager,
and leaves nothing running after a quit:

```sh
./scripts/web-launch-test.sh "target/web-release/forager-web-$(uname -m)" dist
```

The `program` job of Linux CI does both on x86_64 and ARM64 for every pull
request, and starts the file in plain Debian, Ubuntu and Fedora images too.

## Script checks on pull requests

Three more jobs in `.github/workflows/ci.yml` run on every pull request
without a container build. Two of them are plain Bash scripts and the
third needs Node.js, so you can run them all from the checkout before
you push.

This section is the reference for these checks; CONTRIBUTING.md summarizes
it, so update both when a job is added or removed.

The `release-version-check` job ("Release version check self-test") runs the
self-test of `scripts/check-release-version.sh`, which the
[release workflow](releasing.md) uses to check that a tag matches the version
in `Cargo.toml` and `package.json`, and that no other tag already carries the
tag's number. The
job checks only
the script, not the versions in the checkout, so it fails when a change to
the script breaks it. Run the same self-test with:

```sh
./scripts/check-release-version.sh --self-test
```

The `install-script-check` job runs `shellcheck` and the self-test of
`scripts/install.sh`, the script that installs, updates and removes Forager.
The self-test installs from a local folder into a throwaway home, and checks
the menu entry and link handler, an update that keeps settings, a refused
bad checksum that leaves the old program in place, a program that the release
workflow did not sign, a cosign that is not the pinned one, a release the
maintainers withdrew that is refused the same way, a withdrawn-release list
that cannot be read and does not block the install, and both ways of
removing:

```sh
./scripts/install.sh --self-test
```

That self-test uses a stand-in for cosign and needs no network. The job also
runs `./scripts/install.sh --self-test-signature`, which downloads the cosign
version pinned in the script, for both architectures, and checks that the
real program accepts a right signature and refuses one that is not from the
release workflow. Run it after changing the pinned version.

The `format` job ("Check TypeScript and Prettier formatting") runs
`npm run typecheck` for the frontend and its tests, then
`npm run format:check`, on Node.js 22. The format check is the one the Code
style section of CONTRIBUTING.md asks for. It runs over the whole checkout,
not only the files a pull request names. The three files that had already
drifted when the job was added are listed in `.prettierignore`, each entry
to be removed once that file is reformatted (#936). The skin fixture
`tests/fixtures/skins/hive-light.css` is excluded for good: a test
byte-compares it with the stylesheet the Rust code builds, so it is
regenerated by running that test with `FORAGER_WRITE_SKINS=1`, never
reformatted. Run the same checks with:

```sh
npm ci
npm run typecheck
npm run format:check
```

## End-to-end tests

Besides the suites above, Linux CI runs a Playwright suite against the
built UI: the `a11y` job in `.github/workflows/ci.yml` serves `dist/` on
port 5173 and runs every `*.spec.ts` file in [`tests/ui/`](../tests/ui/)
in WebKit. These are not only accessibility and contrast checks: most of
the files are functional tests of what the app's pages do, such as relay
settings, sign-in and feedback. The accessibility gate itself covers every
page of the app: `a11y-pages.spec.ts` runs the full axe scan per page in
both colour schemes and the keyboard order per page (once — the scheme
makes no difference to where the keyboard goes), the spec of each dialog
checks that it keeps the keyboard inside it, the two contrast specs
check colour contrast, and `a11y.spec.ts` keeps the prototype the gate was
built on under test; the manual Orca pass that remains is tracked in
[`docs/spikes/a11y-gate.md`](spikes/a11y-gate.md). A new `*.spec.ts` file
added there runs with the rest. `./scripts/build-linux.sh --test` does not
run this suite, so a change can pass locally and still fail the CI gate.

To run it locally, with Node.js installed (CI uses Node.js 22):

```sh
npm ci
npm run build
npx playwright install --with-deps webkit
npm run test:a11y
```

`--with-deps` installs WebKit's system libraries and needs sudo. Despite
its name, `npm run test:a11y` runs that whole suite. Playwright starts
`npx serve dist -l 5173` itself and reuses a server already listening on
port 5173. `npm run test:a11y:headed` opens the browser window to watch a
run, and the HTML report lands in `playwright-report/`. As with the other
test logs, CI scans `playwright-report/` and `test-results/` for
credentials after the run.

Linux CI also checks hive's signed release assets end to end. The container
test run includes the `the_latest_hive_release_verifies` test in
`crates/forager-core/src/hive/hivectl/download.rs`, which skips itself unless
`FORAGER_E2E_HIVECTL=1` is set; CI sets it, while plain
`./scripts/build-linux.sh --test` leaves it out, so local runs stay
network-free. It downloads the `hivectl-linux-<arch>` assets from hive's latest
release, for the architecture of the runner, and puts them through the same
checksum and cosign-bundle verification the first-run download uses. When
hive's latest release carries no such assets, or GitHub does not answer, the
check reports a skip rather than a failure — the same fail-closed way the
first-run screen then shows no download button.

## Mutation testing (advisory)

A pull request that changes `crates/forager-core/` or `Cargo.lock` also
starts the `Mutation testing (advisory)` workflow
(`.github/workflows/mutation-advisory.yml`). It runs
[`cargo-mutants`](https://mutants.rs/), which makes one small change at a
time, a mutant, to the `forager-core` code your pull request touches, for
example making a function return `true` without doing its work, and runs the
`forager-core` tests against it. A mutant that no test fails on was missed:
the tests may run that code without checking what it does.

The missed mutants are listed under "Mutants no test caught" on the workflow
run's Summary page. The list is advice, not a gate. Missed mutants do not
fail the check, the check is not one that a merge requires, and you do not
have to clear the list before review. Look through it: where a mutant shows
behaviour that should be tested, add a test. Otherwise, leave it, or say in
the pull request why it does not matter.

A green check does not mean that every mutant was caught, or even that all of
them were run. When the summary says "Mutants not measured", the run stopped
early, for example at its 45-minute limit, and the list is incomplete.

To run it locally on Linux, you need Rust and a C compiler. Commit your
change, then run:

```sh
cargo install --locked --version 0.9.154 cargo-nextest
cargo install --locked --version 27.1.0 cargo-mutants
git fetch https://github.com/hivecommons/forager.git main
mkdir -p target
git diff --merge-base FETCH_HEAD > target/pr.diff
cargo mutants --in-diff target/pr.diff -p forager-core --output target
```

The missed mutants are written to `target/mutants.out/missed.txt`.
`cargo mutants` exits with status 2 when it missed some and 3 when a mutant's
tests timed out; neither means the run itself failed. The settings it uses are
in [`.cargo/mutants.toml`](../.cargo/mutants.toml).

## Cargo dependency audit

A pull request that changes `Cargo.lock` also starts the `Cargo dependency
audit` workflow (`.github/workflows/cargo-audit.yml`), and the same workflow
runs on `main` once a week, because advisories are published against versions
that are already locked. It runs
[`cargo audit`](https://github.com/RustSec/cargo-audit) over the lockfile in
the pinned CI image and fails when a crate version in it has a published
advisory, so an update that pulls in a known-vulnerable version is stopped in
the pull request, and a new advisory against an already-locked version is
noticed within a week instead of when someone happens to scan by hand.

Not every report fails the check. A crate that is unmaintained, yanked or
unsound is printed as a warning, and `cargo audit` fails only on
vulnerabilities, so the red check names a version to move off. Warnings are
worth fixing the same way — update the lockfile — but they do not block a
pull request. To see the same output locally, you need Rust and network
access to the RustSec advisory database:

```sh
cargo install --locked --version 0.23.0 cargo-audit
cargo audit
```

### Known audit warnings

Some warnings cannot be fixed by updating the lockfile yet. Each one is listed
here with what keeps it in the lockfile and what to check, so it is a decision
someone made and not a warning everyone has learned to ignore. When the audit
shows the cause is gone, update the lockfile and remove the entry.

- **unsafe-libyaml 0.2.11** (RUSTSEC-2024-0449: unmaintained, the upstream
  repository was archived in March 2024). It is reached only through
  `serde_yaml_ng`, which `crates/forager-core` uses to read `hivectl`'s
  GitHub hosts config (`crates/forager-core/src/hive/hivectl/auth.rs`).
  There is no fixed version to update to; the advisory's suggested
  alternative is a safe-Rust YAML parser such as `saphyr`
  (`serde-saphyr` for serde users), which would drop `unsafe-libyaml`
  from the lockfile when `serde_yaml_ng` is replaced. A vulnerability
  published against it would fail the audit, and swapping the parser
  would then be the fix.
