# Forager Permissions

Forager requests the following permissions beyond the standard app sandbox. Each is required for a specific reason.

---

## Host container runtime access

**Type:** process

**Reason:** Forager needs to start and manage containerized relays using the host's Podman or Docker. This is the core isolation mechanism — every task runs inside a container, never directly on the host.

**Details:**
- Runs podman/docker commands to start/stop relay containers
- Detects the runtime through its socket at $XDG_RUNTIME_DIR (xdg-run/podman, xdg-run/docker), read-only
- Monitors container health and resource usage
- No direct host filesystem access from containers

---

## hivectl execution

**Type:** process

**Reason:** Forager uses hivectl (the hive command-line tool) for all profile management, relay control, and hive interactions. This ensures Forager stays in sync with hive's CLI and never diverges.

**Details:**
- Profile creation, listing, and switching
- Relay start, stop, pause, resume, status, drain
- hivectl version and capability queries
- Inside the Flatpak, spawns hivectl, gh, claude, podman and docker on the host through the Flatpak portal (org.freedesktop.Flatpak)

---

## hive configuration directory (~/.config/hive)

**Type:** filesystem (read-only)

**Reason:** hivectl stores shared profiles, credentials, and relay state in ~/.config/hive. Forager reads this to show current state. The sandbox grant is read-only, so Forager never writes to this directory: profile changes are made by hivectl on the host (see the hivectl execution permission), and Forager's own settings and consent records live in its settings file, not here.

**Details:**
- Read: profiles, credentials (tokens never leave this directory), relay state
- The Flatpak manifest grants --filesystem=~/.config/hive:ro — read-only access, no writes
- New profiles, created when you join a hive, are written by hivectl on the host through the Flatpak portal, not through this grant
- Forager's own settings and consent records live in its settings file (<config_dir>/forager/settings.json — inside the Flatpak, ~/.var/app/io.github.hivecommons.Forager/config/forager/settings.json)
- Tokens are encrypted by hivectl; Forager never reads or writes them directly

---

## Host network access (outbound HTTPS)

**Type:** network

**Reason:** Forager contacts the hive hub API to discover hives, check model/effort requirements, and check for updates. It also asks each listed hive, and GitHub's public API, what the hive works on. The update check asks GitHub whether a newer Forager release exists (at startup and once a day; it only shows a notice and never updates itself). All traffic is HTTPS.

**Details:**
- GET /api/registry: list the hub's public hives with open work (GET /api/hives on hubs without the registry)
- `GET https://api.github.com/repos/<owner>/<repo>`: a hive's repository description, without sign-in
- GET /api/contribute/check — verify model and effort against hive requirements
- GET /api/contribute/status — check relay status
- GET https://api.github.com/repos/hivecommons/forager/releases/latest — latest release tag; no credentials sent, redirects refused
- HTTPS only, no custom ports, no inbound connections

---

## Local Unix socket ($XDG_RUNTIME_DIR/forager/)

**Type:** ipc

**Reason:** The Forager window communicates with the background service over an authenticated Unix socket. This keeps your credentials and state in the service (which persists when the window closes) while the window stays lightweight.

**Details:**
- Socket directory created with 0700 permissions (user-only)
- Auth token file created with 0600 permissions
- Lock file, so a second service leaves a running one's socket alone
- Newline-delimited JSON protocol with versioned commands/events
- No network exposure — local user only

---

## Desktop notifications

**Type:** ipc

**Reason:** Forager shows notifications for login expiry, quota reserve reached, task completion, and when a paused task is handed back to the hive. Uses the platform notification portal (Freedesktop/DBus).

**Details:**
- GitHub login expired
- Claude Code login expired
- Quota reserve reached / reset
- Task completed or handed back
- Update available
- Forager needs attention, when the desktop has no tray to show it
- Talks to org.freedesktop.Notifications on the session bus

---

## Tray icon (status notifier)

**Type:** ipc

**Reason:** Forager shows whether it is working, paused, idle or needs attention as an icon in the desktop's tray, where the desktop has one. It asks the session bus whether a tray host (org.kde.StatusNotifierWatcher) is running; without one, the window title and a notification show the state instead.

**Details:**
- Talks to org.kde.StatusNotifierWatcher on the session bus
- Each state has its own icon shape and colour
- The tray menu says what Forager is doing and can reopen the window

---

## Autostart (XDG autostart or Flatpak Background portal)

**Type:** ipc

**Reason:** The Flatpak build is granted talk access to the Background portal so a future release can offer starting the background service at login. The grant is reserved but not used today: Forager never creates or removes an autostart entry, and start-at-login cannot be enabled or disabled from within the app — no Settings screen exists yet.

**Details:**
- Talks to org.freedesktop.portal.Background on the session bus (granted, reserved for the future start-at-login feature)
- No ~/.config/autostart/forager.desktop entry is written; Forager launches nothing at login
- No in-app control for start-at-login exists yet

---

## Browser integration (GitHub and Claude Code sign-in)

**Type:** network

**Reason:** Forager opens your browser to authorize GitHub or Claude Code. For GitHub it displays a device code and hands the access token to hivectl on standard input. For Claude Code it passes the code you paste to hivectl on standard input. GitHub access tokens stay out of the webview and Forager saves no credentials.
