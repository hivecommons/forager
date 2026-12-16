// Permissions screen logic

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
    reason: "Forager needs to start and manage containerized relays using the host's Podman or Docker. This is the core isolation mechanism — every task runs inside a container, never directly on the host.",
    details: [
      "Runs podman/docker commands to start/stop relay containers",
      "Monitors container health and resource usage",
      "No direct host filesystem access from containers",
    ],
  },
  {
    name: "hivectl execution",
    type: "process",
    reason: "Forager uses hivectl (the hive command-line tool) for all profile management, relay control, and hive interactions. This ensures Forager stays in sync with hive's CLI and never diverges.",
    details: [
      "Profile creation, listing, and switching",
      "Relay start, stop, pause, resume, status, drain",
      "hivectl version and capability queries",
    ],
  },
  {
    name: "hive configuration directory (~/.config/hive)",
    type: "filesystem",
    reason: "hivectl stores shared profiles, credentials, and relay state in ~/.config/hive. Forager reads this to show current state and writes to it when you join a hive or change settings, so hivectl and Forager always agree.",
    details: [
      "Read: profiles, credentials (tokens never leave this directory), relay state",
      "Write: new profiles when joining a hive, consent records",
      "Tokens are encrypted by hivectl; Forager never reads or writes them directly",
    ],
  },
  {
    name: "Host network access (outbound HTTPS)",
    type: "network",
    reason: "Forager contacts the hive hub API to discover hives, check model/effort requirements, and check for updates. All traffic is HTTPS to hivecommons domains.",
    details: [
      "GET /api/hives — list available hives with descriptions and open work",
      "GET /api/contribute/check — verify model and effort against hive requirements",
      "GET /api/contribute/status — check relay status",
      "HTTPS only, no custom ports, no inbound connections",
    ],
  },
  {
    name: "Local Unix socket ($XDG_RUNTIME_DIR/forager/)",
    type: "ipc",
    reason: "The Forager window communicates with the background service over an authenticated Unix socket. This keeps your credentials and state in the service (which persists when the window closes) while the window stays lightweight.",
    details: [
      "Socket directory created with 0700 permissions (user-only)",
      "Auth token file created with 0600 permissions",
      "Newline-delimited JSON protocol with versioned commands/events",
      "No network exposure — local user only",
    ],
  },
  {
    name: "Desktop notifications",
    type: "ipc",
    reason: "Forager shows notifications for login expiry, quota reserve reached, task completion, and when a paused task is handed back to the hive. Uses the platform notification portal (Freedesktop/DBus).",
    details: [
      "GitHub login expired",
      "Claude Code login expired",
      "Quota reserve reached / reset",
      "Task completed or handed back",
      "Update available",
    ],
  },
  {
    name: "Autostart (XDG autostart or Flatpak Background portal)",
    type: "filesystem",
    reason: "If you enable 'Start at login', Forager creates an autostart entry so the background service launches when you log in — without opening the window. You can disable this anytime in Settings.",
    details: [
      "Creates ~/.config/autostart/forager.desktop (XDG) or uses Flatpak Background portal",
      "Service starts with --service flag, no window",
      "Respects your start-at-login setting",
    ],
  },
  {
    name: "Browser integration (OAuth device flow)",
    type: "network",
    reason: "For GitHub sign-in, Forager uses the device authorization flow: it shows you a code and opens github.com/device in your browser. No local web server, no callback URL, no tokens in the window process.",
    details: [
      "Opens system browser to github.com/device",
      "Polls GitHub for token completion",
      "Token piped directly to hivectl on stdin (never in window memory)",
      "Scopes: repo, read:org, workflow (same as hivectl)",
    ],
  },
];

function renderPermissions(): void {
  const container = document.querySelector(".permissions-list");
  if (!container) return;

  container.innerHTML = PERMISSIONS.map((p) => `
    <article class="permission-item">
      <header class="permission-header">
        <h2 class="permission-name">${escapeHtml(p.name)}</h2>
        <span class="permission-type ${p.type}">${p.type}</span>
      </header>
      <p class="permission-reason">${escapeHtml(p.reason)}</p>
      ${p.details && p.details.length > 0 ? `
        <details class="permission-details">
          <summary>Details</summary>
          <ul>
            ${p.details.map((d) => `<li>${escapeHtml(d)}</li>`).join("")}
          </ul>
        </details>
      ` : ""}
    </article>
  `).join("");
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
  btn?.addEventListener("click", () => {
    if (typeof window.__TAURI__ !== "undefined") {
      window.__TAURI__.core.invoke("close_permissions_window");
    } else {
      window.close();
    }
  });
}

document.addEventListener("DOMContentLoaded", () => {
  renderPermissions();
  setupCloseButton();
});

export { PERMISSIONS, renderPermissions, escapeHtml };
