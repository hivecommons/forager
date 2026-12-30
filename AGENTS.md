# Forager agent instructions

Forager's pages run in your browser, served by one program on your Linux
computer; the desktop window is the other front-end over the same background
service, and it is being retired (#798, #805). Shared Rust code lives in
`crates/forager-core`, the Tauri app in `src-tauri`, the local web server
in `crates/forager-web`, and the TypeScript frontend in `ui`.

`crates/forager-web` is the browser-first way into the same background
service (#798). Every command the window registers in `src-tauri` must also
be answered in `crates/forager-web/src/commands.rs`; a test in
`crates/forager-web/src/commands_tests.rs` fails when one is missing. To
build and run it, see [docs/browser.md](docs/browser.md).

Forager is split into a window process and a background service that talk
over a Unix socket; see [docs/architecture.md](docs/architecture.md) for
the two processes, the protocol between them, the reason codes and the
service state machine before changing anything that crosses that boundary.

## Build and test

- From the repository root, run `./scripts/build-linux.sh` to build the
  frontend and Tauri app. The unbundled binary is `target/release/forager`.
- Run `./scripts/build-linux.sh --test` to build and run the Rust workspace
  and frontend test suites. Linux CI runs this command on pull requests with
  `CONTAINER_ENGINE=docker`.
- Test runs end with `./scripts/credential-scan.sh` over the logs kept in
  `target/test-logs/` (and, in the accessibility job, over the Playwright
  report and snapshots). Anything shaped like a token or key fails the
  build, so never print credentials, even fake ones, from a test.
- `./scripts/check-file-size.sh` reports `.rs` and `.ts` files that grow past
  800 non-test lines, or past their entry in
  `scripts/file-size-baseline.txt`. Move code out of such a file; do not raise
  its entry. `--test` and `--coverage` run this too, as a warning for now.
- CI also runs an advisory `cargo-mutants` job on pull requests that change
  `crates/forager-core` or `Cargo.lock`. Its missed mutants do not fail the
  check; see
  [Mutation testing](docs/building.md#mutation-testing-advisory).
- Install Podman or Docker on the build host. The script prefers Podman when
  available. Running the app requires a Linux desktop with WebKitGTK 4.1.

## Conventions

- Keep Hive interactions behind the `Hive` interface in
  `crates/forager-core/src/hive/`. Use `hivectl` for local Hive operations and
  public HTTP endpoints for remote operations. Preserve capability checks and
  fallbacks for older Hive installations.
- "Help with this page" opens the section of `docs/` that the button names in
  `data-help-page` and `data-help-section`. A change to what a page shows or
  does also changes that section, in the same pull request, so that the help
  describes the page as it is.
- Sign off commits and use a descriptive subject with a prefix such as
  `docs:`, `feat:`, or `build:`, following the repository's recent history.
