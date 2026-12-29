# Forager in the browser

Forager is becoming a browser-first application
([#798](https://github.com/hivecommons/forager/issues/798)): its pages run in
your own browser, served by a small program on your computer, instead of in
a desktop window. This page is about the work so far. It is for testers and
contributors. The way to install it, and the link that opens Forager at a
hive, come later.

## Trying it

Build the frontend and the program, then start it from the repository root:

```sh
npm ci && npm run build
cargo build -p forager-web
FORAGER_UI_DIR=dist target/debug/forager-web
```

Forager starts its background service, if it isn't running yet, and opens a
tab in your default browser. If the computer has no desktop (no `DISPLAY` or
`WAYLAND_DISPLAY`), or if you pass `--no-browser`, it prints the address to
open instead. The address works once, for one minute. Start Forager again to
get a new one.

Quit the desktop window first: the window and the browser version share one
background service, and its relays.

- Starting Forager again while it runs opens a new tab on the Forager that
  already runs. It doesn't start a second one.
- Closing a tab stops nothing, just as closing the window doesn't.
- Every open tab shows a change of state without a reload.
- A tab left open after Forager has quit, or crashed, says so at the top of
  the page.
- Desktop notifications (a sign-in that ended, a task handed back, a
  withdrawn release) come from the background service, whether a tab is open
  or not.
- **Quit Forager** ends the background service and the program.

### What doesn't work in the browser yet

These pages and steps still need the desktop window. Each is listed in
`crates/forager-web/src/commands_tests.rs` until the browser version can do
it:

- the setup checks, installing hivectl, and the GitHub and Claude Code
  sign-ins on the first-run page, and **Start** on the Status page, which
  runs the setup checks first;
- watching and controlling a session;
- the Feedback page.

## How it is kept safe

Any website you visit can make your browser send requests to your own
computer. Other programs, and other users, can be on it too. So the server:

- listens on `127.0.0.1` only, so no other computer can reach it;
- closes any connection whose other end belongs to another user of this
  computer, before reading anything from it. Linux reports the owner of every
  local TCP connection in `/proc/net/tcp`;
- answers a request only when it names the server as `127.0.0.1:<port>`.
  Another host name is refused, even one that points at this computer;
- refuses requests from other websites, for reading as well as for changing
  something. A request whose `Origin` isn't the server's own, or whose
  `Sec-Fetch-Site` is not `same-origin`, is refused. A request without
  either header, as a program sends rather than a browser, is not refused
  by that check: it still needs the secret. And `Sec-Fetch-Site: none`, the
  browser's word for an address the person opened themselves, is accepted
  for opening a page, which the address with the one-time ticket needs. A
  command must also carry the header `X-Forager-Request`, which no other
  website can add without asking the server first, and the server never
  agrees;
- refuses any request without the secret of the Forager that runs now. The
  secret is new at every start. A browser gets it only as an `HttpOnly`,
  `SameSite=Strict` cookie, in exchange for the one-time ticket in the address
  Forager opens, so no page or script can read it. It's never logged. The
  secret and the port are also kept in `$XDG_RUNTIME_DIR/forager/browser.json`,
  which only you can read, and which is trusted only while the Forager that
  wrote it still runs, so that starting Forager again can ask the running one
  for a ticket — and opens a tab only at the address that Forager itself
  names.

As in the window, API keys go from a page to the service, and never from the
service to a page. The code is in `crates/forager-web/src/guard.rs`,
`peer.rs` and `secret.rs`, and each point has a test there.
