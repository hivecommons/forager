# Forager Permissions

Forager requests the following permissions beyond the standard app sandbox. Each is required for a specific reason.

This list is checked against the Flatpak manifest
(`flatpak/io.github.hivecommons.Forager.yml`) on every pull request: a D-Bus
name or filesystem grant in the manifest's `finish-args` that this document
does not name fails the build. The display, network and GPU grants need no
entry. See [Script checks on pull requests](building.md#script-checks-on-pull-requests).

---

## Host container runtime access

**Type:** process

**Reason:** Hive relay tasks run inside containers on the host, so Forager needs Podman or Docker installed and shows a setup error until one is. Forager itself never manages containers: starting, stopping and monitoring them belongs to hivectl and the hive relay.

**Details:**
- During setup, runs podman info, docker info and podman version to see whether containers can run — inside the Flatpak, on the host through the Flatpak portal. When there is no Podman or Docker, a shell there also reads /etc/os-release or /usr/lib/os-release and looks whether /run/ostree-booted is there, so that the setup step can show the install command for your system. The setup checks send none of it anywhere
- Checks the isolation runtime each relay reports is one of podman, docker or krun, and stops a relay that reports none (a relay outside a container must not run)
- Never starts, stops, pauses or monitors containers itself — relay control goes through hivectl (see "hivectl execution")
- While a session window is open, runs one docker exec or podman exec in that relay's container, inside the Flatpak through its portal. It reads the screen of the relay's tmux session about once a second to show it, and ends with the window. When you choose Take control there, a second one attaches to the session and types your keys, until you go back to watching, close the window or press no key for ten minutes. Nothing of the session or your keys is saved or logged: only whether the session's command could be read at all, never what it shows
- The Flatpak manifests request read-only access to the runtime sockets at $XDG_RUNTIME_DIR (xdg-run/podman, xdg-run/docker); no Forager code reads them — they remain from the socket-detection design in the spike (docs/spikes/flatpak-host-access.md), which the version probe replaced

---

## hivectl execution

**Type:** process

**Reason:** Forager uses hivectl (the hive command-line tool) for all profile management, relay control, and hive interactions. This ensures Forager stays in sync with hive's CLI and never diverges.

**Details:**
- Profile creation, listing, and switching
- Joining a hive at its own address: `hivectl hives add <hive> --hub <address>` registers with the hive there and saves the profile. The address is the one you typed, in the form hivectl keeps, and one without encryption waits for your acceptance before Forager runs the join (see "Host network access")
- Named relays beside the hive's own: `hives add <hive> --relay <name> --backend <tool> --model <model> --effort <effort>` saves one (without `--model` and `--effort` for Bob, which chooses both itself, and with an empty `--effort` for a tool that keeps the effort of its own setup), after `backends check <tool>` has hivectl look for the tool's program and record that it is there, and `hives remove <name> --yes` removes it together with its instance directory and records. The removal is destructive and `--yes` skips hivectl's confirmation prompt, because Forager runs hivectl with no terminal to answer it
- The AI tool saved on a hive's own profile: `hives set <hive> -o json --backend <tool> --model "" --effort ""` changes it, after the same `backends check <tool>`, and `hives set <hive> -o json --clear-ai-tool` removes it. Forager runs neither while the hive's own relay runs, and only when you confirm the change on the Hives page
- An API key saved for an AI tool is given to `hivectl relay start` in that program's environment, inside the Flatpak through a pipe, never on a command line. hivectl hands it to the relay's container by name
- Relay start, stop, pause, resume, status, drain
- When you set an agent role for a relay, Forager adds `HIVE_AGENT_ROLE=<role>` to the environment of the one `hivectl relay start` call for that relay; without a role it adds nothing
- When a relay is started with a model and effort, Forager adds `AGENT_BACKEND=claude`, `AGENT_MODEL=<model>` and `AGENT_REASONING_EFFORT=<effort>` to the environment of that one `hivectl relay start` call; without them it adds none of the three. For a tool that keeps the effort of its own setup, such as OpenRouter, `AGENT_REASONING_EFFORT` is empty, and the relay tells the hive that the effort is not known. Forager refuses, before it runs hivectl, a chosen model or effort that is empty or contains a space, a single or double quote, `$`, a backtick, a backslash, a comma or a control character. A profile that saves its own model or effort in hivectl keeps it: hivectl uses the saved value and not the one Forager adds. The same goes for a saved backend, so Forager reads `hivectl hives list` before the start and refuses to start a profile that saves another AI tool than the chosen one; for Claude Code, a list that cannot be read does not stop the start
- When agy is the AI tool, Forager adds `AGENT_BACKEND=agy` and `HIVE_AGY_PERSIST_AUTH=1` to the environment of the `hivectl relay start` call, also without a model. The second has hivectl keep the Google sign-in you make inside the relay's container in its own folder on this computer, and give it to the next one. Forager never reads it
- When Bob is the AI tool, Forager adds `AGENT_BACKEND=bob` to the environment of the `hivectl relay start` call, and your API key as `BOB_API_KEY`. It empties `BOBSHELL_API_KEY`, the older name for that key, because Bob refuses to run when the two differ. It never adds a model or an effort: Bob chooses both itself
- When Cline is the AI tool, Forager adds `AGENT_BACKEND=cline` to the environment of the `hivectl relay start` call, also without a model, and reads `hivectl version` before it. hivectl copies the API key of the chosen model's provider, and no other, from the Cline folder on this computer (`~/.cline/data/settings/providers.json`, or in `HIVE_CLINE_CONFIG_DIR`) for the relay's container. Forager never reads it
- When Codex is the AI tool, Forager adds `AGENT_BACKEND=codex` to the environment of the `hivectl relay start` call, also without a model. hivectl copies the Codex folder on this computer (`~/.codex`, or `CODEX_HOME`), with the sign-in in it, for the relay's container. Forager never reads it
- When GitHub Copilot is the AI tool, Forager adds `AGENT_BACKEND=copilot` to the environment of the `hivectl relay start` call, also without a model. Copilot works with the GitHub sign-in that hivectl gives every relay's container. hivectl also copies Copilot's folder on this computer (`~/.copilot`), if there is one, for the container. Forager never reads it
- When Goose is the AI tool, Forager adds `AGENT_BACKEND=goose` to the environment of the `hivectl relay start` call, also without a model, and the chosen model a second time as `GOOSE_MODEL`, where Goose reads it. hivectl copies the Goose folder on this computer (`~/.config/goose`), with the ChatGPT sign-in in it, for the relay's container. Forager never reads it
- When Oh My Pi is the AI tool, Forager adds `AGENT_BACKEND=omp` to the environment of the `hivectl relay start` call, also without a model. hivectl copies the settings and the sign-in of the chosen model's provider, or without one that of the model Oh My Pi is set to, or all of them, from the Oh My Pi folder on this computer (`~/.omp`) for the relay's container, and writes a sign-in that was renewed there back. Forager never reads it
- When OpenHands is the AI tool, Forager adds `AGENT_BACKEND=openhands` to the environment of the `hivectl relay start` call, also without a model, and the chosen model a second time as `LLM_MODEL`, where OpenHands reads it. It empties `LLM_API_KEY` and `LLM_BASE_URL`, so a key or an address in your own environment does not take the place of what OpenHands is set up with. It reads `hivectl version` before that call. hivectl copies one file of OpenHands on this computer (`agent_settings.json` in `~/.openhands`, or in `OPENHANDS_PERSISTENCE_DIR`), with the API key in it, for the relay's container. Forager never reads it
- When Pi is the AI tool, Forager adds `AGENT_BACKEND=pi` to the environment of the `hivectl relay start` call, also without a model. hivectl copies the Pi folder on this computer (`~/.pi`), with the sign-in of the chosen model's provider in it, for the relay's container. Forager never reads it. hivectl gives a Pi container this computer's network, so it can reach programs that listen on this computer
- When OpenRouter, LiteLLM, llm-d or vLLM is the AI tool, Forager adds `AGENT_BACKEND=litellm` to the environment of the `hivectl relay start` call, also without a model, and the address Claude Code talks to as `HIVE_LITELLM_ENDPOINT`: always `https://openrouter.ai/api` for OpenRouter, and the one you gave in Preferences for LiteLLM, llm-d and vLLM. Forager reads `hivectl version` before that call. hive runs Claude Code with that address in place of Anthropic's. When no key is saved for your own server, Forager adds `ANTHROPIC_API_KEY=unused`, because Claude Code sends nothing without a key. A key saved for llm-d or vLLM goes in `ANTHROPIC_AUTH_TOKEN`; for the others it goes in `ANTHROPIC_API_KEY`. Forager empties the other of the two, and `HIVE_LITELLM_API_KEY`, so a key in your own environment does not go to this server
- For an AI tool that does not say how much is left, such as Pi, Forager adds `HIVE_CONTRIBUTOR_QUOTA_GUARD=off`, so the relay works without a usage reading, and `HIVE_MAX_NEW_TASKS=<number>`, unless you chose no limit. It adds neither for any other tool. For a relay that you gave a monthly spending cap with hivectl it leaves the first one out, because that would switch the cap off too
- Before each `hivectl relay start`, Forager runs `docker info` on the host, and `podman info` when Docker's daemon does not answer. When Docker's daemon does not answer and Podman can run containers, it adds `HIVE_CONTAINER_RUNTIME=podman` to the environment of that one call, so hivectl does not start the relay under a Docker that cannot run it; when Docker answers it adds nothing, and when `HIVE_CONTAINER_RUNTIME` is already set in Forager's own environment it runs neither and adds nothing
- When a memory or CPU limit has been chosen for a relay's hive, Forager adds `HIVE_CONTAINER_MEMORY=<memory>` (a number of GB, as `6g`) and `HIVE_CONTAINER_CPUS=<cpus>` to the environment of the one `hivectl relay start` call for that relay: the hive's own limit, or else the one chosen for every hive, and each of the two only when it was chosen; a limit nobody chose is not passed, so hivectl's own applies. A relay that is already running keeps the limits it was started with, and the hive's named relays get the same limits, except for what a relay has of its own in its **Settings**
- hivectl version and capability queries
- When hivectl or Claude Code is missing or not signed in, the setup checks have a shell on the host look for hivectl and claude on your PATH and in ~/.local/bin, to say whether to install the program or to log out and back in
- When hivectl is not installed and hive's latest release has a signed one, the setup checks offer to download it. Only when you choose that, Forager verifies the file and has a shell on the host write it to ~/.local/bin/hivectl; it never replaces a hivectl that is there
- Inside the Flatpak, spawns hivectl, gh, claude, podman and docker on the host through the Flatpak portal (org.freedesktop.Flatpak)

---

## hive configuration directory (~/.config/hive)

**Type:** filesystem (read-only)

**Reason:** hivectl stores shared profiles, credentials, and relay state in ~/.config/hive. The sandbox grant is read-only, so Forager never writes to this directory: joining a hive and changing profiles is hivectl's work on the host (see "hivectl execution"), and Forager's own settings and consent records live in its settings file, not here. Forager reads the directory for one thing, the stored GitHub sign-in; profiles and relay state are read by spawning hivectl, not through this grant.

**Details:**
- The Flatpak manifests grant --filesystem=~/.config/hive:ro — read-only access, no writes
- Read: the GitHub sign-in file gh/hosts.yml, to check whether a stored sign-in still works; inside the Flatpak, a ~/.config/hive created after Forager started is not visible in the sandbox, so the file is read by cat on the host through the Flatpak portal instead
- The token in gh/hosts.yml is the GitHub CLI's plaintext format, not encrypted; verifying a stored sign-in and sending a report from the Feedback page send it to https://api.github.com over HTTPS (see "Host network access"), and Forager never writes it anywhere
- Profiles and relay state are read by spawning hivectl on the host (hives list, relay status), never by reading this directory
- New profiles, created when you join a hive, are written by hivectl on the host through the Flatpak portal, not through this grant
- Forager's own settings and consent records live in its settings file (<config_dir>/forager/settings.json — inside the Flatpak, ~/.var/app/io.github.hivecommons.Forager/config/forager/settings.json), not here

---

## Host network access (outbound HTTPS, and a hive at its own address)

**Type:** network

**Reason:** Forager contacts the hive hub API to discover hives, check model/effort requirements, and check for updates. It also asks each listed hive, and GitHub's public API, what the hive works on. The update check asks GitHub whether a newer Forager release exists and reads the repository's list of withdrawn releases (at startup and about once a day while the computer is on, or again in an hour after a check that failed; it only shows a notice and never updates itself). During GitHub browser sign-in, Forager itself also speaks to github.com's OAuth device-flow endpoints, listed below — the only flow that mints a GitHub access token. To check a stored GitHub sign-in, Forager sends that token to GitHub's API, listed below. Traffic to the hub and to GitHub is always HTTPS. A hive that is not on a hub is joined at its own address instead, which you type yourself: that address may start with http:// or ws:// and use any port, and what Forager itself asks there never carries a credential. Joining such a hive, starting or adding a relay for it, and asking it for your finished tasks are refused until you have accepted, for that hive and that address, that the connection is not encrypted.

**Details:**
- GET /api/registry: list the hub's public hives with open work (GET /api/hives on hubs without the registry); a hub is asked over HTTPS only
- `GET https://api.github.com/repos/<owner>/<repo>`: a hive's repository description, without sign-in
- GET /api/contribute/status — asked of a hive at its own address, without a login and without registering anything, when you type that address to join the hive: what the hive says about itself (its open work and its description) is shown before anything is joined. The address is asked as you typed it, also over http:// before you have accepted that, because nothing but the request is sent
- GET /api/contribute/check — verify model and effort against hive requirements, and find which of the models Forager offers the hive accepts. A hive joined at its own address is asked there, also over http:// — this check is not held back for your acceptance — but it never carries a credential
- GET /api/contribute/status — check relay status; a hive joined at its own address is asked there, also over http://, never with a credential
- GET /api/contribute/runs: the tasks you finished on the chosen hive; sent with your GitHub username, without a credential, redirects refused. Not asked, and the username not even looked up, while the hive's unencrypted address is one you have not accepted
- GET /api/theme.css: the skin of the chosen hive, read for its colours, font and corners unless you chose a skin in Preferences; no credentials sent, redirects refused. Not asked while the hive's unencrypted address is one you have not accepted
- GET https://api.github.com/repos/hivecommons/forager/releases/latest — latest release tag; no credentials sent, redirects refused
- GET https://api.github.com/user — verify a stored GitHub sign-in still works and still has the scopes hive work needs, and learn the username to ask the hive about; sent with the stored token (see "hive configuration directory")
- GET https://api.github.com/repos/hivecommons/forager/issues — the open issues, read when you open the Feedback page and compared with your title on this computer; no credentials sent, redirects refused
- POST https://api.github.com/repos/hivecommons/forager/issues — your report, only when you press Send on the Feedback page; sent with the stored token, or by the GitHub CLI when Forager uses its sign-in. If no answer comes, the newest issues of your account there are read the same way, to look for the report
- GET https://raw.githubusercontent.com/hivecommons/forager/main/known-bad-releases.json — withdrawn-release list, to warn when the running version was pulled back; no credentials sent, redirects refused
- POST https://github.com/login/device/code — start GitHub sign-in: sends the OAuth client ID and the `repo read:org workflow` scope; contacted only during browser sign-in
- POST https://github.com/login/oauth/access_token — poll until GitHub returns the access token: sends the OAuth client ID and the device code; the token arrives in the reply and is handed to hivectl on standard input; contacted only during browser sign-in
- https://github.com/login/device — the verification page Forager opens in your browser, where you enter the sign-in code; your browser visits it, not Forager
- GET https://openrouter.ai/api/v1/key — what is left of your OpenRouter key's spending limit, asked when you save the key and when a relay starts while it is saved; sent with that key, redirects refused
- GET https://api.github.com/repos/hivecommons/hive/releases/latest: whether hive's latest release has a signed hivectl, asked only while hivectl is not installed; no credentials sent, redirects refused
- GET https://github.com/hivecommons/hive/releases/download/...: hivectl, its checksum and its signature bundle, only when you choose to download it; no credentials sent, redirects followed only to github.com and githubusercontent.com
- The hub and GitHub are reached over HTTPS only, on their standard ports. A hive at its own address is reached where you typed it, which may be an http:// or ws:// address on any port; nothing Forager itself sends there carries a credential, and registering with the hive, which hivectl does on the host (see "hivectl execution"), waits for your acceptance as the next item says
- Joining a hive at an unencrypted address, starting or adding a relay for it, and asking it for your finished tasks are refused until you accept that the connection to that hive at that address is not encrypted. The acceptance is kept for that hive and that address alone, so a hive that moves to another address is asked again. No inbound connections

---

## Local Unix socket ($XDG_RUNTIME_DIR/forager/)

**Type:** ipc

**Reason:** The Forager window communicates with the background service over an authenticated Unix socket. This keeps your credentials and state in the service (which persists when the window closes) while the window stays lightweight.

**Details:**
- Socket directory created with 0700 permissions (user-only)
- Auth token file created with 0600 permissions
- Lock file, so a second service leaves a running one's socket alone
- Owns a session-bus name (dev.hivecommons.forager.SingleInstance), so starting Forager again opens the window of the Forager already running instead of a second one; the Flatpak is granted this name
- Newline-delimited JSON protocol with versioned commands/events
- No network exposure — local user only

---

## Local web server for Forager in the browser (127.0.0.1 and 127.0.0.2)

**Type:** network

**Reason:** In the browser version (`forager-web`, see [Forager in the browser](browser.md)), Forager's pages are served to your own browser by a server on this computer.

**Details:**
- Listens on 127.0.0.1 for the pages, on port 47837, or on a free port when that one is taken. Listens on no other address than 127.0.0.1 and 127.0.0.2
- Also listens on 127.0.0.2, another origin to a browser, for the tabs that show one relay's session, on the same port when it is free. A session tab carries its own HttpOnly cookie, which the server gives only for a one-time ticket and which names that one relay's session; from there the tab may only look at and control that session, and no other command of Forager. The pages on 127.0.0.1 refuse every request a session tab sends them
- Closes every connection from another user of this computer. It reads /proc/net/tcp to find the owner of each one
- On 127.0.0.1, answers only requests that name it as 127.0.0.1, come from its own pages and carry the secret of this start. A browser gets the secret as an HttpOnly cookie, in exchange for a one-time ticket. On 127.0.0.2, answers only requests that name it as 127.0.0.2 and carry a session tab's cookie, and then only the commands of that tab's session
- Writes the port and the secret to $XDG_RUNTIME_DIR/forager/browser.json, mode 0600, so that starting Forager again opens a tab on the running one. Removes the file when it ends
- Opens the first tab with xdg-open. On a computer without a desktop it prints the address instead
- Sends desktop notifications itself, to org.freedesktop.Notifications on the session bus (see "Desktop notifications")

---

## Desktop notifications

**Type:** ipc

**Reason:** Forager shows a notification when a sign-in has ended, when a paused task is handed back to the hive and when the running version was withdrawn. Uses the platform notification portal (Freedesktop/DBus).

**Details:**
- GitHub login expired
- Claude Code login expired
- API key refused by the server of the AI tool
- Paused task handed back
- Running version withdrawn because of a known problem
- Forager needs attention, when the desktop has no tray to show it
- Talks to org.freedesktop.Notifications on the session bus

---

## Tray icon (status notifier)

**Type:** ipc

**Reason:** Forager shows whether it is working, paused, idle or needs attention as an icon in the desktop's tray, where the desktop has one. It asks the session bus whether a tray host (org.kde.StatusNotifierWatcher) is running; without one, the window title and a notification show the state instead.

**Details:**
- Talks to org.kde.StatusNotifierWatcher on the session bus
- Writes the icon image under $XDG_RUNTIME_DIR/tray-icon, where the tray host reads it; the Flatpak shares that folder with the host (xdg-run/tray-icon:create)
- Each state has its own icon shape and colour
- The tray menu says what Forager is doing and can reopen the window

---

## Autostart (XDG autostart or Flatpak Background portal)

**Type:** ipc

**Reason:** Forager can start its background service at login. Inside the Flatpak sandbox it can neither write the session's autostart directory (its own config directory is private to the app) nor name a binary path the host could run, so it asks the Background portal instead: the portal runs on the host, writes the autostart entry there itself, and builds its Exec from the command Forager hands it, so the entry works outside the sandbox. Outside the Flatpak (a build run directly from the repository), Forager writes the standard XDG autostart entry itself. There is no in-app control for start-at-login yet: the Preferences page does not have one.

**Details:**
- Talks to org.freedesktop.portal.Background on the session bus, to ask for the login entry
- Inside the Flatpak the portal writes the autostart entry on the host; Forager writes none itself, and keeps the granted choice in its own settings
- Outside the Flatpak, Forager writes ~/.config/autostart/forager.desktop itself, running the same --service command
- No in-app control for start-at-login exists yet

---

## Password store

**Type:** process

**Reason:** Some AI tools have no sign-in of their own and need an API key. Forager keeps such a key in the desktop's password store.

**Details:**
- Runs libsecret's `secret-tool`, which the Flatpak's runtime carries. The key goes to it on stdin, never on a command line
- Inside the Flatpak, libsecret keeps the keys in Forager's own folder, encrypted with a key from the desktop's Secret portal. Every Flatpak app may ask that portal, so no permission is requested, and Forager cannot read other programs' passwords
- Outside the Flatpak, libsecret uses the desktop's Secret Service, such as KWallet or GNOME Keyring
- `tool-keys.json` beside Forager's settings says which tools have a key, never the key
- The key saved for your own server is removed when its address becomes that of another server or is emptied, so no server is sent the key of another one. A key is not saved when the address became that of another server after you entered it
- A running relay has its key in the environment of its container, so `podman inspect` or `docker inspect` shows it to anyone who can run them as you. Forager itself never shows a saved key again, writes it to no log, and does not put it in a feedback report
- Forager itself sends one saved key over the network: the OpenRouter key, to `openrouter.ai`, to read what is left of its spending limit (see "Host network access")
- The address of a server is no secret: it is in `tool-addresses.json` beside Forager's settings. Forager refuses an address with a user name or password in it
- **Remove** in Preferences deletes the key from the store. A relay that runs keeps the key it was started with until it stops
- Without a working password store, saving a key is refused and nothing is kept

---

## Browser integration (GitHub and Claude Code sign-in)

**Type:** network

**Reason:** Forager opens your browser to authorize GitHub or Claude Code. For GitHub it displays a device code and hands the access token to hivectl on standard input. For Claude Code it passes the code you paste to hivectl on standard input. GitHub access tokens stay out of the webview and Forager saves no credentials. For GitHub, Forager itself calls github.com directly — the two device-flow endpoints and the verification page are listed under "Host network access" — and the browser is only sent to the verification page to enter the code. Forager also opens the page of the task a relay works on at github.com, only when you choose its link on the Status page.
