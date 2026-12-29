# Building Forager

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

Before the build, `--test` also runs `scripts/check-file-size.sh`, which
counts the non-test lines of the tracked `.rs` and `.ts` files. It reports a
file that has more than 800, or, for the files listed in
`scripts/file-size-baseline.txt`, more than the number there. When you split
a listed file, lower or remove its entry in the same pull request; do not
raise one. The check only warns for now. After the first release that
contains it, it will fail the build.

Use `./scripts/build-linux.sh --coverage` to run the same checks and write
Rust workspace coverage to `target/lcov.info`. Linux CI collects this
report on x86_64 and uploads it to Codecov.

## End-to-end tests

Besides the suites above, Linux CI runs a Playwright suite against the
built UI: the `a11y` job in `.github/workflows/ci.yml` serves `dist/` on
port 5173 and runs every `*.spec.ts` file in [`tests/ui/`](../tests/ui/)
in WebKit. These are not only accessibility and contrast checks: most of
the files are functional tests of what the app's pages do, such as relay
settings, sign-in and feedback. A new `*.spec.ts` file added there runs
with the rest. `./scripts/build-linux.sh --test` does not run this suite,
so a change can pass locally and still fail the CI gate.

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

To run it locally on Linux, you need Rust, a C compiler, `pkg-config` and the
OpenSSL development headers. Commit your change, then run:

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
