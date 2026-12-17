# Forager

A Linux desktop application for Hive contributors.

## Build on Linux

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

## More documentation

- [Permissions](docs/permissions.md): what Forager requests beyond the
  standard app sandbox, and why.
- [Hive change proposals](docs/hive-changes/README.md): the changes Forager
  needs in hive, and what it does until each lands.
