# Forager Permissions

Forager requests the following permissions beyond the standard app sandbox. Each is required for a specific reason.

---

## Host container runtime access

**Type:** process

**Reason:** Forager needs to start and manage containerized relays using the host's Podman or Docker. This is the core isolation mechanism — every task runs inside a container, never directly on the host.

**Details:**
- Runs podman/docker commands to start/stop relay containers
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

---

## hive configuration directory (~/.config/hive)

**Type:** filesystem

**Reason:** hivectl stores shared profiles, credentials, and relay state in ~/.config/hive. Forager reads this to show current state and writes to it when you join a hive or change settings, so hivectl and Forager always agree.

**Details:**
- Read: profiles, credentials (tokens never leave this directory), relay state
- Write: new profiles when joining a hive, consent records
- Tokens are encrypted by hivectl; Forager never reads or writes them directly

---

## Host network access (outbound HTTPS)

**Type:** network

**Reason:** Forager contacts the hive hub API to discover hives, check model/effort requirements, and check for updates. All traffic is HTTPS to hivecommons domains.

**Details:**
- GET /api/hives — list available hives with descriptions and open work
- GET /api/contribute/check — verify model and effort against hive requirements
- GET /api/contribute/status — check relay status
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

---

## Autostart (XDG autostart or Flatpak Background portal)

**Type:** filesystem

**Reason:** If you enable 'Start at login', Forager creates an autostart entry so the background service launches when you log in — without opening the window. You can disable this anytime in Settings.

**Details:**
- Creates ~/.config/autostart/forager.desktop (XDG) or uses Flatpak Background portal
- Service starts with --service flag, no window
- Respects your start-at-login setting

---

## Browser integration (OAuth device flow)

**Type:** network

**Reason:** For GitHub sign-in, Forager uses the device authorization flow: it shows you a code and opens github.com/device in your browser. No local web server, no callback URL, no tokens in the window process.

**Details:**
- Opens system browser to github.com/device
- Polls GitHub for token completion
- Token piped directly to hivectl on stdin (never in window memory)
- Scopes: repo, read:org, workflow (same as hivectl)
