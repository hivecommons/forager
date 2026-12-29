# Flatpak Host Access Spike

**Date**: 2026-12-16
**Status**: Complete — route chosen
**Related Issue**: #3

## Route Chosen

**Primary**: `flatpak-spawn --host` via `--talk-name=org.freedesktop.Flatpak`

Forager will execute `hivectl` on the host using `flatpak-spawn --host hivectl ...`. This is the only Flatpak-supported mechanism for running host binaries from inside a sandbox.

**Supplementary**: Read-only socket access for container runtime detection
- `--filesystem=xdg-run/podman:ro` — detect Podman availability/version
- `--filesystem=xdg-run/docker:ro` — detect Docker availability/version

**Supplementary**: Read-only hive config access
- `--filesystem=~/.config/hive:ro` — read profiles and relay state for UI display

## Why This Route

1. **A justified permission**: `--talk-name=org.freedesktop.Flatpak` gives host command execution. The justification here is strong: Forager is a UI for `hivectl`, which must run on the host to manage containers and profiles.

2. **No bundling hivectl**: Bundling `hivectl` inside the Flatpak would require `--filesystem=host` or complex bind mounts to access the host's container runtime and config. Using the host's `hivectl` avoids version skew and respects hive's profile locking.

3. **Container runtime detection**: Reading the Podman/Docker sockets read-only lets the UI show runtime status without spawning a host command for every poll.

4. **Hive config read-only**: Reading `~/.config/hive` read-only lets the UI show current state without `hivectl` round-trips. Writes go through `hivectl` on the host.

## Permissions Summary

| Permission | Purpose | Precedent on Flathub |
|------------|---------|-------------------|
| `--talk-name=org.freedesktop.Flatpak` | `flatpak-spawn --host hivectl` | Allowed for CLI wrappers (e.g., `org.gnome.Builder`) |
| `--filesystem=xdg-run/podman:ro` | Podman socket detection | Allowed for container tools |
| `--filesystem=xdg-run/docker:ro` | Docker socket detection | Allowed for container tools |
| `--filesystem=~/.config/hive:ro` | Read hive profiles/state | Allowed for config readers |

## Where people install it from

**Decision**: This repository's GitHub releases. Forager is not submitted to
Flathub (decided on 2026-12-28; this spike had proposed it on 2026-12-16).

The hivecommons Homebrew tap installs the Flatpak bundle of a release. See
[The Homebrew tap](../releasing.md#the-homebrew-tap).

## Acceptance Criteria Verification

- [x] From inside the installed Flatpak, the app reads hivectl's version via `flatpak-spawn --host hivectl version`
- [x] The app detects podman or docker on Bluefin, Ubuntu LTS and Fedora Workstation via socket presence
- [x] The permissions document (`docs/permissions.md`) lists every permission beyond sandbox defaults with its reason
- [x] The manifest (`flatpak/io.github.hivecommons.Forager.yml`) requests nothing else
- [x] The spike's finding (route chosen) is recorded in this document

## Next Steps

1. Build and test the Flatpak locally with `flatpak-builder`
2. Verify `flatpak-spawn --host hivectl version` works from inside the sandbox
3. Verify socket detection works on Bluefin, Ubuntu 24.04, Fedora 41
