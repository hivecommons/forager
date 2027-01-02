# Forager in the browser

Forager serves its pages in your own browser. `scripts/install.sh` installs,
updates and removes it. The one
program file it fetches is part of every release from
[v0.1.0-rc2](https://github.com/hivecommons/forager/releases/tag/v0.1.0-rc2)
on. Until a release for general use exists, the command installs nothing: it
asks the latest release, which on GitHub is never a pre-release, and only
pre-releases exist so far — download the file by hand instead, as
[Installing it by hand](#installing-it-by-hand) describes. Every
`forager-web` file is signed by the release workflow, and the script refuses
to install one whose signature does not check.

## The program file

Forager in the browser is one file, `forager-web-x86_64` or
`forager-web-aarch64`. Its pages are inside it. It needs a Linux system with
glibc 2.36 or newer, as Fedora, Debian 12 and Ubuntu 24.04 and later have,
and no desktop toolkit.
On Windows it runs in WSL2. There is no macOS or native Windows build yet:
macOS is tracked in #956, and native Windows has not been decided.

### Installing it by hand

The install command in the [README](../README.md#install) does these steps
for you. To do them yourself:

1. Quit Forager if it runs.
2. Download the file for your computer (`uname -m` prints which) and the
   `.sha256` and `.sigstore.json` files beside it from the
   [releases](https://github.com/hivecommons/forager/releases).
3. In the folder you downloaded them to, check the file, and go on only when
   both commands succeed. The checksum shows the download is whole; the
   signature (needs [cosign](https://docs.sigstore.dev/cosign/system_config/installation/)
   3 or newer) shows Forager's release workflow built it:

   ```sh
   f="forager-web-$(uname -m)"
   sha256sum --check "$f.sha256"
   cosign verify-blob --bundle "$f.sigstore.json" \
     --certificate-identity-regexp '^https://github\.com/hivecommons/forager/\.github/workflows/release\.yml@refs/tags/v' \
     --certificate-oidc-issuer https://token.actions.githubusercontent.com "$f"
   ```

4. Put it in your home folder, and start it:

   ```sh
   install -D -m 755 "forager-web-$(uname -m)" ~/.local/bin/forager-web
   ~/.local/bin/forager-web
   ```

5. For the app menu and for `forager://` links, save this as
   `~/.local/share/applications/io.github.hivecommons.Forager.desktop`, with
   your own home folder in the `Exec` line:

   ```ini
   [Desktop Entry]
   Type=Application
   Name=Forager
   Exec=/home/you/.local/bin/forager-web %u
   Terminal=false
   Categories=Development;
   MimeType=x-scheme-handler/forager;
   ```

   Then make it the program for those links:

   ```sh
   xdg-mime default io.github.hivecommons.Forager.desktop x-scheme-handler/forager
   ```

## Moving an older installation

Open the old app and choose **Quit Forager** before installing the browser
version. Let it finish or hand back any current task, and confirm the relay
has stopped. Closing the old window alone leaves the service running.

- **Desktop build:** Remove the old `forager` executable and any app-menu
  entry you made for it. Keep your Forager configuration directory, the
  profiles hivectl saved in `~/.config/hive`, and your desktop keyring. The
  browser program uses those same settings, consent records, profiles and
  saved keys.
- **Flatpak:** After quitting, run
  `flatpak uninstall io.github.hivecommons.Forager`. Add `--user` for a
  per-user installation. Its separate settings under
  `~/.var/app/io.github.hivecommons.Forager` are left on disk and do not need
  to be moved.

Check `${XDG_CONFIG_HOME:-$HOME/.config}/autostart/` for an old Forager entry
before logging in again. If you had start-at-login enabled for the desktop
build, keep the entry and replace its `Exec` line with
`Exec=/home/you/.local/bin/forager-web --service`, using the actual installed
path. If the entry launches the Flatpak, remove it. To enable start-at-login
for Forager, save the following as
`~/.config/autostart/io.github.hivecommons.Forager.desktop`, again with the
actual path:

```ini
[Desktop Entry]
Type=Application
Name=Forager
Exec=/home/you/.local/bin/forager-web --service
Terminal=false
```

Open Forager from the app menu after installing it. It opens in your default
browser.

## Trying it from a checkout

Build the frontend and the program, then start it from the repository root:

```sh
npm ci && npm run build
cargo build -p forager-web
FORAGER_UI_DIR=dist target/debug/forager-web
```

`FORAGER_UI_DIR` names the folder the pages are read from, also for a program
that has them inside. To build the one program file instead, see
[Building Forager](building.md#the-program-for-the-browser).

Forager starts its background service, if it isn't running yet, and opens a
tab in your default browser. If the computer has no desktop (no `DISPLAY` or
`WAYLAND_DISPLAY`), if you pass `--no-browser`, or if no browser could be
opened — the opener ends with a failure when it finds none, as on WSL2 — it
prints the address to open instead. The address works once, for one minute.
Start Forager again to get a new one.

`forager-web --version` prints the version, the same one **Preferences** shows,
and ends. It starts nothing and opens no tab.


- The tab opens at **Status**, or at **Welcome** until you have agreed to the
  consent statement. That holds for every start, also while Forager runs and
  after a quit.
- Starting Forager again while it runs opens a new tab on the Forager that
  already runs. It doesn't start a second one, also while the background
  service is busy ending a relay. Starting a build other than the one that
  runs ends the older one, which hands its task back, and starts in its
  place; the page it opens offers to start the same relays again.
- Closing a tab stops nothing, and neither does closing the terminal
  Forager was started from: the service and the pages go on, as when
  Forager is started from the app menu. Ctrl-C in that terminal still ends
  Forager and stops its relays.
- Every open tab shows a change of state without a reload. The tabs share
  one connection for that: one tab listens to Forager and tells the others,
  and when it closes another takes over. A browser keeps only six
  connections open to Forager, so a connection in every tab would leave the
  seventh tab blank and every button waiting. Twenty tabs and more work.
  A browser that cannot share this way, one without Web Locks or
  `BroadcastChannel`, opens a connection in each tab, as before.
- A tab left open from a Forager that ended without Quit, at a logout for
  instance, keeps saying that Forager is not running once Forager starts
  again: reload it. It no longer listens for the other tabs, so a tab opened
  on the Forager that runs shows its state and its changes as usual.
- A page opened while the background service is busy, for instance while a
  relay stops, appears at once in the skin you chose. A page opened while the
  service does not answer at all has Forager's own look, and puts on your
  skin as soon as the service answers again.
- A tab left open after Forager has quit says only that, over the whole page:
  nothing on it can be used. One left open after a crash says so at the top of
  the page, and offers to restart the service.
- The background service sends desktop notifications even with every tab
  closed. Relays that share a sign-in or API key issue share one notification.
  Other attention episodes are reported once per relay. The service also
  notifies you when a paused task is handed back or a release is withdrawn.
- **Quit Forager** ends the background service and the program.

### Watching and controlling a session

**Open session** on a relay opens a tab with that relay's session, on an
address of its own: `127.0.0.2`, not `127.0.0.1`. To a browser these are two
origins, as two websites are, and that is the point: a session shows what an
AI at work on other people's repositories writes, so its tab is kept apart
from everything else.

- Each relay's session has its own path and an `HttpOnly` cookie scoped to
  that path. The server sets the cookie in exchange for a one-time ticket.
  Opening another relay's session or reloading a tab keeps each tab on
  its original relay.
- The server checks that the path and cookie match before answering the
  four session commands: look, take control, type and go back to watching.
  Every other command and the stream of events are unavailable to session tabs.
- After Forager quits, start it from the app menu and choose **Open session**
  on the relay's card to open a fresh tab.
- The pages on `127.0.0.1` refuse every request a session tab sends them, as
  they refuse any other website's, so nothing that may come to run in a
  session tab can reach the rest of Forager. The two origins cannot read
  each other's cookies.
- The screen is read about once a second, keys go to the AI only while you
  have control, and control ends by itself after ten minutes without a key.
- A browser does not tell Forager when a tab closes. So once a session tab
  has asked for nothing for a minute, Forager ends what
  reads and controls that session, in the container too: the tab was closed,
  or is out of sight. A tab that comes back shows the session again; its
  control has ended, and **Take control** gives it back.

### The first run, and the Feedback page

Every page works in the browser: the setup checks, installing hivectl, the
GitHub and Claude Code sign-ins, **Start** (which runs the setup checks
first), and the Feedback page. What each does beyond the page is the
program's, not the page's:

- The setup checks read the computer: the container runtime, hivectl and its
  abilities, the stored sign-ins. **Install hivectl** downloads, verifies and
  installs it the same way.
- A sign-in opens your browser itself, at GitHub's device-code page or
  Claude Code's sign-in page, and the page shows the code to type there. When
  no browser can be opened — a computer without a working `xdg-open`, WSL2
  among them — the sign-in goes on all the same: the browser that shows
  Forager's page is enough, and the step links the page to open, GitHub's
  device page beside its code and Claude Code's sign-in page beside the ask
  for its code. The GitHub sign-in can be cancelled while it waits for you. A
  browser does not tell Forager when the page that began a sign-in is closed
  or reloaded, so the ask for Claude Code's code ends by itself after five
  minutes, and the GitHub sign-in ends with the device code GitHub gave,
  whose life GitHub bounds.
- The Feedback page sends a report, and its diagnostics include the log,
  which both `forager-web` processes write under the XDG state dir
  (`~/.local/state/forager` by default). Finishing a report in the browser
  opens GitHub's issue page with the report filled in; when no browser can be
  opened, the review links that page instead, and the report is pasted there
  as it would have been.

## A link that opens Forager at a hive

A web page — a hive's contributor page, one day — can open Forager at a
hive with a link of Forager's own scheme, which names the hive by its
address:

```text
forager://hive/<the hive's address, percent-encoded>
```

For example, `forager://hive/https%3A%2F%2Fhub.example%2Fbees` opens Forager
at `https://hub.example/bees`. The desktop has to know the scheme, which the
installed program registers; until then, from a checkout, the program takes
the link as its argument:

```sh
FORAGER_UI_DIR=dist target/debug/forager-web \
  'forager://hive/https%3A%2F%2Fhub.example%2Fbees'
```

- It works whether Forager runs or not: a running Forager opens the tab, and
  one that doesn't run starts, as a plain start does.
- The link only points at the hive. The tab lands on the Hives page with the
  hive asked and shown in its own card under "Before you start", marked
  "Opened from its page"; the hive chosen before stays chosen until the
  contributor joins or starts the linked one, or chooses "Work for" it.
  Choices changed on that card are kept in the page until Start. The card asks
  the hive whether it accepts the choices it shows, and Start changes nothing
  the hive does not accept. Joining it stays the
  contributor's own act, and nothing is joined, agreed, started or changed
  by the link itself.
- The first time, the Welcome page and the consent statement come first, and
  the hive is still named after them, so the person the link brought lands
  on it.
- A link whose hive is not valid, or that does not answer, gets the Hives
  page's message for it, which the page scrolls to, and nothing else happens.

The link is read in `crates/forager-web/src/link.rs`, the address it names
is carried through the pages in `ui/linked-hive.ts`, and the hive it opened
is shown by `ui/choose-hive-linked.ts`.

## How it is kept safe

Any website you visit can make your browser send requests to your own
computer. Other programs, and other users, can be on it too. So the server:

- listens on `127.0.0.1` only — and on `127.0.0.2` for the session tabs —
  so no other computer can reach it;
- closes any connection whose other end belongs to another user of this
  computer, before reading anything from it. Linux reports the owner of every
  local TCP connection in `/proc/net/tcp`;
- closes a connection that takes more than 10 seconds to send the headers
  of a request, or that starts no new request for 10 seconds, so that
  connections left half open do not pile up. An answer, and a tab's stream
  of events, may last as long as they need;
- answers a request only when it names the server as `127.0.0.1:<port>` for
  the pages, or `127.0.0.2:<port>` for the session tabs. Another host name is
  refused, even one that points at this computer;
- refuses requests from other websites, for reading as well as for changing
  something. A request whose `Origin` isn't the server's own, or whose
  `Sec-Fetch-Site` is not `same-origin`, is refused. A request without
  either header, as a program sends rather than a browser, is not refused
  by that check: it still needs the secret. And `Sec-Fetch-Site: none`, the
  browser's word for an address the person opened themselves, is accepted
  for opening a page, which the address with the one-time ticket needs.
  `/open?ticket=…` also takes a `cross-site` navigation, because Forager
  opens a session tab from the pages' origin on `127.0.0.2`, another site to
  a browser; the one-time ticket is the protection there, and a request
  from elsewhere fails on its ticket. A
  command must also carry the header `X-Forager-Request`, which no other
  website can add without asking the server first, and the server never
  agrees;
- on the pages' origin, `127.0.0.1`, refuses any request without the secret
  of the Forager that runs now (a session tab carries a cookie of its own
  instead, see below). The secret is new at every start. A browser gets it
  only as an `HttpOnly`, `SameSite=Strict` cookie, in exchange for the
  one-time ticket in the address Forager opens, so no page or script can
  read it. It's never logged. The
  secret and the port are also kept in `$XDG_RUNTIME_DIR/forager/browser.json`,
  which only you can read, and which is trusted only while the Forager that
  wrote it still runs, so that starting Forager again can ask the running one
  for a ticket — and opens a tab only at the address that Forager itself
  names;
- sends a `Content-Security-Policy` with every answer. It
  bounds what a script that came to run in a page can do — load nothing and
  reach nothing but Forager's own pages, GitHub and Claude — and keeps
  another site from showing a Forager page inside itself;
- limits a session tab to watching and controlling the one session whose
  path and `HttpOnly` cookie match, on the origin of `127.0.0.2` — a different origin
  to a browser, whose cookie the pages' origin cannot read and whose requests
  the pages' origin refuses. The program itself decides which relay a tab
  shows; it cannot rest on anything the page says about itself. This, too,
  has a test that fails without it.

API keys go from a page to the service, and never from the
service to a page. The code is in `crates/forager-web/src/guard.rs`,
`peer.rs`, `secret.rs`, `session.rs` and `server.rs`, and each point has a
test there.
