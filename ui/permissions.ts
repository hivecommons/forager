// Permissions screen logic

import { invoke } from "./tauri.js";

interface Permission {
  name: string;
  type: "filesystem" | "process" | "network" | "ipc";
  reason: string;
  details?: string[];
}

const PERMISSIONS: Permission[] = [
  {
    name: "Host container runtime access",
    type: "process",
    reason:
      "Hive relay tasks run inside containers on the host, so Forager needs Podman or Docker installed and shows a setup error until one is. Forager itself never manages containers: starting, stopping and monitoring them belongs to hivectl and the hive relay.",
    details: [
      "During setup, runs podman info, docker info and podman version to see whether containers can run — inside the Flatpak, on the host through the Flatpak portal. When there is no Podman or Docker, a shell there also reads /etc/os-release or /usr/lib/os-release and looks whether /run/ostree-booted is there, so that the setup step can show the install command for your system. The setup checks send none of it anywhere",
      "Checks the isolation runtime each relay reports is one of podman, docker or krun, and stops a relay that reports none (a relay outside a container must not run)",
      'Never starts, stops, pauses or monitors containers itself — relay control goes through hivectl (see "hivectl execution")',
      "While a session window is open, runs one docker exec or podman exec in that relay's container, inside the Flatpak through its portal. It reads the screen of the relay's tmux session about once a second to show it, and ends with the window. When you choose Take control there, a second one attaches to the session and types your keys, until you go back to watching, close the window or press no key for ten minutes. Nothing of the session or your keys is saved or logged: only whether the session's command could be read at all, never what it shows",
      "The Flatpak manifests request read-only access to the runtime sockets at $XDG_RUNTIME_DIR (xdg-run/podman, xdg-run/docker); no Forager code reads them — they remain from the socket-detection design in docs/spikes/flatpak-host-access.md, which the version probe replaced",
    ],
  },
  {
    name: "hivectl execution",
    type: "process",
    reason:
      "Forager uses hivectl (the hive command-line tool) for all profile management, relay control, and hive interactions. This ensures Forager stays in sync with hive's CLI and never diverges.",
    details: [
      "Profile creation, listing, and switching",
      'Joining a hive at its own address: hivectl hives add <hive> --hub <address> registers with the hive there and saves the profile. The address is the one you typed, in the form hivectl keeps, and one without encryption waits for your acceptance before Forager runs the join (see "Host network access")',
      "Relay start, stop, pause, resume, status, drain",
      "hivectl version and capability queries",
      "When hivectl or Claude Code is missing or not signed in, the setup checks have a shell on the host look for hivectl and claude on your PATH and in ~/.local/bin, to say whether to install the program or to log out and back in",
      "Inside the Flatpak, spawns hivectl, gh, claude, podman and docker on the host through the Flatpak portal (org.freedesktop.Flatpak)",
      "When hivectl is not installed and hive's latest release has a signed one, the setup checks offer to download it. Only when you choose that, Forager verifies the file and has a shell on the host write it to ~/.local/bin/hivectl; it never replaces a hivectl that is there",
    ],
  },
  {
    name: "hive configuration directory (~/.config/hive)",
    type: "filesystem",
    reason:
      "hivectl stores shared profiles, credentials, and relay state in ~/.config/hive. The sandbox grant is read-only, so Forager never writes to this directory: joining a hive and changing profiles is hivectl's work on the host (see \"hivectl execution\"), and Forager's own settings and consent records live in its settings file, not here. Forager reads the directory for one thing, the stored GitHub sign-in; profiles and relay state are read by spawning hivectl, not through this grant.",
    details: [
      "The Flatpak manifests grant --filesystem=~/.config/hive:ro — read-only access, no writes",
      "Read: the GitHub sign-in file gh/hosts.yml, to check whether a stored sign-in still works; inside the Flatpak, a ~/.config/hive created after Forager started is not visible in the sandbox, so the file is read by cat on the host through the Flatpak portal instead",
      'The token in gh/hosts.yml is the GitHub CLI\'s plaintext format, not encrypted; verifying a stored sign-in and sending a report from the Feedback page send it to https://api.github.com over HTTPS (see "Host network access"), and Forager never writes it anywhere',
      "Profiles and relay state are read by spawning hivectl on the host (hives list, relay status), never by reading this directory",
      "New profiles, created when you join a hive, are written by hivectl on the host through the Flatpak portal, not through this grant",
      "Forager's own settings and consent records live in its settings file (<config_dir>/forager/settings.json — inside the Flatpak, ~/.var/app/io.github.hivecommons.Forager/config/forager/settings.json), not here",
    ],
  },
  {
    name: "Host network access (outbound HTTPS, and a hive at its own address)",
    type: "network",
    reason:
      "Forager contacts the hive hub API to discover hives, check model/effort requirements, and check for updates. It also asks each listed hive, and GitHub's public API, what the hive works on. Traffic to the hub and to GitHub is always HTTPS. A hive that is not on a hub is joined at its own address instead, which you type yourself: that address may start with http:// or ws:// and use any port, and what Forager itself asks there never carries a credential. Joining such a hive, starting or adding a relay for it, and asking it for your finished tasks are refused until you have accepted, for that hive and that address, that the connection is not encrypted.",
    details: [
      "GET /api/registry: list the hub's public hives with open work (GET /api/hives on hubs without the registry); a hub is asked over HTTPS only",
      "GET https://api.github.com/repos/<owner>/<repo>: a hive's repository description, without sign-in",
      'GET https://api.github.com/user — verify a stored GitHub sign-in still works, and learn the username to ask the hive about; sent with the stored token (see "hive configuration directory")',
      "GET https://api.github.com/repos/hivecommons/forager/issues — the open issues, read when you open the Feedback page and compared with your title on this computer; no credentials sent, redirects refused",
      "POST https://api.github.com/repos/hivecommons/forager/issues — your report, only when you press Send on the Feedback page; sent with the stored token, or by the GitHub CLI when Forager uses its sign-in. If no answer comes, the newest issues of your account there are read the same way, to look for the report",
      "GET /api/contribute/status — asked of a hive at its own address, without a login and without registering anything, when you type that address to join the hive: what the hive says about itself (its open work and its description) is shown before anything is joined. The address is asked as you typed it, also over http:// before you have accepted that, because nothing but the request is sent",
      "GET /api/contribute/check — verify model and effort against hive requirements, and find which of the models Forager offers the hive accepts. A hive joined at its own address is asked there, also over http:// — this check is not held back for your acceptance — but it never carries a credential",
      "GET /api/contribute/status — check relay status; a hive joined at its own address is asked there, also over http://, never with a credential",
      "GET /api/contribute/runs: the tasks you finished on the chosen hive; sent with your GitHub username, without a credential, redirects refused. Not asked, and the username not even looked up, while the hive's unencrypted address is one you have not accepted",
      "GET /api/theme.css: the skin of the chosen hive, read for its colours, font and corners unless you chose a skin in Preferences; no credentials sent, redirects refused. Not asked while the hive's unencrypted address is one you have not accepted",
      "GET https://openrouter.ai/api/v1/key — what is left of your OpenRouter key's spending limit, asked when you save the key and when a relay starts while it is saved; sent with that key, redirects refused",
      "GET https://api.github.com/repos/hivecommons/hive/releases/latest: whether hive's latest release has a signed hivectl, asked only while hivectl is not installed; no credentials sent, redirects refused",
      "GET https://github.com/hivecommons/hive/releases/download/...: hivectl, its checksum and its signature bundle, only when you choose to download it; no credentials sent, redirects followed only to github.com and githubusercontent.com",
      'The hub and GitHub are reached over HTTPS only, on their standard ports. A hive at its own address is reached where you typed it, which may be an http:// or ws:// address on any port; nothing Forager itself sends there carries a credential, and registering with the hive, which hivectl does on the host (see "hivectl execution"), waits for your acceptance as the next item says',
      "Joining a hive at an unencrypted address, starting or adding a relay for it, and asking it for your finished tasks are refused until you accept that the connection to that hive at that address is not encrypted. The acceptance is kept for that hive and that address alone, so a hive that moves to another address is asked again. No inbound connections",
    ],
  },
  {
    name: "Local Unix socket ($XDG_RUNTIME_DIR/forager/)",
    type: "ipc",
    reason:
      "The Forager window communicates with the background service over an authenticated Unix socket. This keeps your credentials and state in the service (which persists when the window closes) while the window stays lightweight.",
    details: [
      "Socket directory created with 0700 permissions (user-only)",
      "Auth token file created with 0600 permissions",
      "Lock file, so a second service leaves a running one's socket alone",
      "Newline-delimited JSON protocol with versioned commands/events",
      "No network exposure — local user only",
    ],
  },
  {
    name: "Local web server for Forager in the browser (127.0.0.1 and 127.0.0.2)",
    type: "network",
    reason:
      "In the browser version (forager-web, see Forager in the browser), Forager's pages are served to your own browser by a server on this computer.",
    details: [
      "Listens on 127.0.0.1 for the pages, on port 47837, or on a free port when that one is taken. Listens on no other address than 127.0.0.1 and 127.0.0.2",
      "Also listens on 127.0.0.2, another origin to a browser, for the tabs that show one relay's session, on the same port when it is free. A session tab carries its own HttpOnly cookie, which the server gives only for a one-time ticket and which names that one relay's session; from there the tab may only look at and control that session, and no other command of Forager. The pages on 127.0.0.1 refuse every request a session tab sends them",
      "Closes every connection from another user of this computer. It reads /proc/net/tcp to find the owner of each one",
      "On 127.0.0.1, answers only requests that name it as 127.0.0.1, come from its own pages and carry the secret of this start. A browser gets the secret as an HttpOnly cookie, in exchange for a one-time ticket. On 127.0.0.2, answers only requests that name it as 127.0.0.2 and carry a session tab's cookie, and then only the commands of that tab's session",
      "Writes the port and the secret to $XDG_RUNTIME_DIR/forager/browser.json, mode 0600, so that starting Forager again opens a tab on the running one. Removes the file when it ends",
      "Opens the first tab with xdg-open. On a computer without a desktop it prints the address instead",
      'Sends desktop notifications itself, to org.freedesktop.Notifications on the session bus (see "Desktop notifications")',
    ],
  },
  {
    name: "Desktop notifications",
    type: "ipc",
    reason:
      "Forager shows a notification when a sign-in has ended, when a paused task is handed back to the hive and when the running version was withdrawn. Uses the platform notification portal (Freedesktop/DBus).",
    details: [
      "GitHub login expired",
      "Claude Code login expired",
      "Paused task handed back",
      "Running version withdrawn because of a known problem",
      "Forager needs attention, when the desktop has no tray to show it",
      "Talks to org.freedesktop.Notifications on the session bus",
    ],
  },
  {
    name: "Tray icon (status notifier)",
    type: "ipc",
    reason:
      "Forager shows whether it is working, paused, idle or needs attention as an icon in the desktop's tray, where the desktop has one. It asks the session bus whether a tray host (org.kde.StatusNotifierWatcher) is running; without one, the window title and a notification show the state instead.",
    details: [
      "Talks to org.kde.StatusNotifierWatcher on the session bus",
      "Each state has its own icon shape and colour",
      "The tray menu says what Forager is doing and can reopen the window",
    ],
  },
  {
    name: "Autostart (XDG autostart or Flatpak Background portal)",
    type: "ipc",
    reason:
      "Forager can start its background service at login. Inside the Flatpak sandbox it can neither write the session's autostart directory (its own config directory is private to the app) nor name a binary path the host could run, so it asks the Background portal instead: the portal runs on the host, writes the autostart entry there itself, and builds its Exec from the command Forager hands it, so the entry works outside the sandbox. Outside the Flatpak (a build run directly from the repository), Forager writes the standard XDG autostart entry itself. There is no in-app control for start-at-login yet: the Preferences page does not have one.",
    details: [
      "Talks to org.freedesktop.portal.Background on the session bus, to ask for the login entry",
      "Inside the Flatpak the portal writes the autostart entry on the host; Forager writes none itself, and keeps the granted choice in its own settings",
      "Outside the Flatpak, Forager writes ~/.config/autostart/forager.desktop itself, running the same --service command",
      "No in-app control for start-at-login exists yet",
    ],
  },
  {
    name: "Password store",
    type: "process",
    reason:
      "Some AI tools have no sign-in of their own and need an API key. Forager keeps such a key in the desktop's password store.",
    details: [
      "Runs secret-tool, which gets the key on standard input, never on a command line",
      "Forager cannot read other programs' passwords inside the Flatpak",
      "A file beside Forager's settings says which tools have a key, never the key",
      "A running relay has its key in its container, where podman inspect or docker inspect shows it to anyone who can run them as you",
      "Forager itself sends the OpenRouter key to openrouter.ai, to read what is left of its spending limit",
      "Remove in Preferences deletes the key",
    ],
  },
  {
    name: "Browser integration (GitHub and Claude Code sign-in)",
    type: "network",
    reason:
      "Forager opens your browser to authorize GitHub or Claude Code. For GitHub it displays a device code and hands the access token to hivectl on standard input. For Claude Code it passes the code you paste to hivectl on standard input. GitHub access tokens stay out of the webview and Forager saves no credentials.",
    details: [
      "Opens system browser to github.com/device",
      "Polls GitHub for token completion",
      "Token piped directly to hivectl on stdin (never in window memory)",
      "Scopes: repo, read:org, workflow (same as hivectl)",
      "Opens the task a relay works on at github.com, only when you choose its link on the Status page",
    ],
  },
];

function renderPermissions(): void {
  const container = document.querySelector(".permissions-list");
  if (!container) return;

  container.innerHTML = PERMISSIONS.map(
    (p, i) => `
    <article class="card" aria-labelledby="permission-${i + 1}">
      <div class="card-header">
        <h2 class="card-title permission-name" id="permission-${i + 1}">${escapeHtml(p.name)}</h2>
        <span class="chip chip-${p.type}">${p.type}</span>
      </div>
      <p class="card-text card-text-large">${escapeHtml(p.reason)}</p>
      ${
        p.details && p.details.length > 0
          ? `
        <details class="disclosure permission-details">
          <summary>Details</summary>
          <div class="disclosure-body">
            <ul>
              ${p.details.map((d) => `<li>${escapeHtml(d)}</li>`).join("")}
            </ul>
          </div>
        </details>
      `
          : ""
      }
    </article>
  `,
  ).join("");
}

function escapeHtml(text: string): string {
  return text
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#039;");
}

function setupCloseButton(): void {
  const btn = document.getElementById("btn-close-permissions");
  btn?.addEventListener("click", () => void invoke("close_permissions_window"));
}

document.addEventListener("DOMContentLoaded", () => {
  renderPermissions();
  setupCloseButton();
});
