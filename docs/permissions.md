# Forager Flatpak Permissions

This document lists every permission Forager requests beyond the standard Flatpak sandbox defaults, with the reason for each.

## Permissions Requested

### `--talk-name=org.freedesktop.Flatpak`
**Reason**: Required to use `flatpak-spawn --host` for executing host commands. Forager needs to run `hivectl` on the host to manage relays, read hive configuration, and check container runtime availability. The Flatpak portal is the only supported mechanism for a sandboxed app to launch host binaries.

### `--filesystem=xdg-run/podman:ro`
**Reason**: Read-only access to the Podman socket (`$XDG_RUNTIME_DIR/podman/podman.sock`) to detect whether Podman is available and query its version without requiring host command execution. This allows Forager to show container runtime status in the UI.

### `--filesystem=xdg-run/docker:ro`
**Reason**: Read-only access to the Docker socket (`$XDG_RUNTIME_DIR/docker.sock`) for the same purpose as the Podman socket — detecting Docker availability and version on systems using Docker instead of Podman.

### `--filesystem=~/.config/hive:ro`
**Reason**: Read-only access to hive's configuration directory. Forager reads `profiles.yaml` and relay state files to display current hive membership, relay status, and configuration without modifying them. Write access is not requested; all mutations go through `hivectl` spawned on the host.

### `--share=network`
**Reason**: Network access for calling hive's public HTTP API (hub discovery, hive status, model/effort checks, contributor API). Forager does not accept incoming connections.

### `--socket=wayland` and `--socket=fallback-x11`
**Reason**: Standard GUI display protocols. Required for the Tauri webview to render on Wayland and X11 desktops.

### `--talk-name=org.freedesktop.Notifications`
**Reason**: Desktop notifications for expired login alerts, quota reserve reached, and task completion notices. Uses the standard Freedesktop Notifications portal.

### `--talk-name=org.freedesktop.secrets`
**Reason**: Access to the Secret Service keyring (via libsecret) for storing and retrieving the local channel authentication token used between the Forager window and background service. No provider credentials are stored here.

### `--system-talk-name=org.freedesktop.systemd1`
**Reason**: D-Bus access to systemd user manager for querying service status and enabling/disabling the Forager autostart unit. This is the standard way to manage user services on systemd-based distributions.

### `--talk-name=org.freedesktop.portal.Background`
**Reason**: The Background portal allows Forager to register a background service that starts at login and continues running when the window is closed. This is required for the "keeps working with the window closed" requirement.

## Permissions NOT Requested

- `--filesystem=home` or `--filesystem=host` — broad host filesystem access is not needed; all host interactions go through `flatpak-spawn --host` or specific socket paths.
- `--device=all` — no device access required.
- `--talk-name=org.freedesktop.Flatpak` for installation — Forager does not install other Flatpaks.
- `--share=ipc` — not needed; communication uses Unix sockets in `$XDG_RUNTIME_DIR/forager/`.

## Permission Review Checklist

- [ ] Each permission has a documented reason above
- [ ] No permission is requested without a corresponding code path
- [ ] Read-only is used where write is not required (`xdg-run/podman`, `xdg-run/docker`, `~/.config/hive`)
- [ ] The manifest requests nothing beyond this list
