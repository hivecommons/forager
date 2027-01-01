# Contributing to Forager

Thanks for helping improve Forager. Its pages run in your browser, served by
one program on your Linux computer; the desktop window is the other
front-end over the same background service, and it is being retired
(#798, #805). Shared Rust code lives in `crates/forager-core`, the window
in `src-tauri` and the local web server in `crates/forager-web`; the
frontend in `ui` is TypeScript.

## Getting started

1. Fork the repository and clone your fork.
2. Create a branch from `main`.
3. Make your change, keeping it focused on one topic.

## Finding work and getting help

For a place to start, look at the issues labelled
[`good first issue`](https://github.com/hivecommons/forager/labels/good%20first%20issue)
and [`help wanted`](https://github.com/hivecommons/forager/labels/help%20wanted).
For live help, join the [Hive Commons Discord](https://hivecommons.dev/discord)
or come to the [community
meeting](https://docs.hivecommons.dev/docs/community/meetings), held every
other Thursday at 10:00 AM Eastern.

You can also help without writing code: try the newest test build and report
what does not work, as [Testing Forager](docs/testing.md) describes.

## Building and testing

With Podman or Docker installed, run:

```sh
./scripts/build-linux.sh          # build
./scripts/build-linux.sh --test   # build and run the Rust and frontend tests
```

Set `CONTAINER_ENGINE=docker` to select Docker. CI runs the same script on
every pull request.

To type-check the frontend and its tests, install the Node.js dependencies
and run:

```sh
npm ci
npm run typecheck
```

Test runs keep their logs in `target/test-logs/` and finish with
`./scripts/credential-scan.sh` over them; a log carrying anything shaped like
a token or key fails the build. Run `./scripts/credential-scan.sh --self-test`
to check the scanner itself.

Four script checks also run on every pull request: one compares the Flatpak
manifest's permissions with `docs/permissions.md`, one self-tests the release
scripts, one runs `shellcheck` and the self-test of `scripts/install.sh`
(`./scripts/install.sh --self-test`), and one checks Prettier formatting
and type-checks the frontend tests (`npm run typecheck` and
`npm run format:check`). See
[Script checks on pull requests](docs/building.md#script-checks-on-pull-requests)
for what they check and how to run them locally.

CI additionally runs a Playwright end-to-end suite over the built UI
(`tests/ui/`) that `--test` does not cover; see
[End-to-end tests](docs/building.md#end-to-end-tests) for the local commands.

A pull request that changes `crates/forager-core/` or `Cargo.lock` also gets
an advisory mutation run, which lists changes to the code that no test
caught. It does not block a merge; see
[Mutation testing](docs/building.md#mutation-testing-advisory) for what to do
with the list and how to run it locally.

A pull request that changes `Cargo.lock` is also audited against the RustSec
advisory database, and the same audit runs weekly on `main`, so a new advisory
against an already-locked version is caught without a pull request; see
[Cargo dependency audit](docs/building.md#cargo-dependency-audit).

## Code style

Formatting defaults live in `.editorconfig`; please use an editor that
honours it. Run `cargo fmt` on Rust changes before committing, and
`npm run format` on TypeScript, CSS and HTML changes (the frontend's
Prettier setup; `npm run format:check` verifies it without writing).

## Commits and pull requests

- Use conventional commit prefixes such as `feat:`, `fix:`, `docs:` and
  `chore:`.
- Sign off every commit (`git commit -s`) to certify the Developer
  Certificate of Origin.
- Reference the issue your change addresses, for example `Fixes #123`.
- Fill in the pull request template and keep pull requests small.

## Reporting issues

Use the issue templates to report bugs or propose features. Include steps to
reproduce, what you expected, and your distribution and desktop environment.

Please do not report security vulnerabilities in public issues — see
[SECURITY.md](SECURITY.md) for the private reporting path and for what
counts as security-sensitive in Forager.

### Design requests

An idea about how Forager looks, sent from the app's Feedback page, says
"Design request. Needs an approved mock-up before any code." in its first
line. For maintainers:

- It keeps the `hold` label until a mock-up is approved and is on the issue.
- GitHub leaves the label out when the sender may not set labels. Do not give
  such an issue `triage/accepted` before its mock-up is approved and on it.

## Code of conduct

By participating in this project you agree to abide by its
[Code of Conduct](CODE_OF_CONDUCT.md). Behavioural concerns, including
harassment, can be reported privately to
[conduct@hivecommons.dev](mailto:conduct@hivecommons.dev).

## License

By contributing you agree that your contributions are licensed under the
Apache-2.0 license.
