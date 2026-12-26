# Build and test Forager on Linux

Use this skill when a change needs Linux build or test validation. With
Podman or Docker installed, run these commands from the repository root:

- Build the TypeScript frontend and Tauri app with `./scripts/build-linux.sh`.
- Run the Rust workspace and frontend test suites with
  `./scripts/build-linux.sh --test`, the same command Linux CI runs on
  pull requests.

The script prefers Podman when available. Set `CONTAINER_ENGINE=docker`
to select Docker, as Linux CI does.

The script does not run the Playwright end-to-end suite in `tests/ui/`
that CI's `a11y` job runs on every pull request; the "End-to-end tests"
section of [Building Forager](../docs/building.md) gives the local commands.
