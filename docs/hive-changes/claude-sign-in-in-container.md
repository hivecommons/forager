# Claude Code sign-in with a browser link, without a terminal

**Hive issue:** [hivecommons/hive#24542](https://github.com/hivecommons/hive/issues/24542) — landed (issue closed)

**Design-table row:** "AI tool sign-in from inside the contributor container
with a browser link, if not already possible" (Forager core needs it for
Claude Code only).

## Summary

Give hivectl a command that runs Claude Code's sign-in for a contributor
relay and reports the browser link and result as machine-readable output, so
a client can show the link, let the contributor finish sign-in in their
browser, and pass back any code, without a terminal.

## Today

- In container mode the launcher stages the **host's** Claude Code login into
  the container, access token only, and re-stages it every 60 seconds when the
  host's Claude Code has refreshed it. The launcher never refreshes the host
  login itself. When the host login expires, the fix is to start `claude` on
  the host, or run `claude` and `/login` there
  ([`src/docs/contributor-relay.md:640-644`](https://github.com/hivecommons/hive/blob/174bef3a02eafa63c2fb2f84aaa4d221f9386d90/src/docs/contributor-relay.md#L640-L644)).
- A `/login` inside the container "still works, but only for that run"
  (same lines), and it is typed into the agent's terminal pane.
- So signing in needs a terminal on the host, and keeping signed in needs the
  host's Claude Code to run now and then.

Verified when filing: Claude Code's login flow prints a URL and accepts a
pasted code non-interactively, so the whole of this is a hive change. The
outcome is recorded on hivecommons/hive#24542, which closed with
`hivectl ai-login claude` implemented.

## Proposed contract

- `hivectl ai-login claude [--relay <name>] -o json` runs Claude Code's login
  flow (on the host when Claude Code is installed there, otherwise in the
  contributor image with a hive-owned, owner-only credentials directory
  mounted) and streams JSON lines:

  ```jsonc
  { "schema": "hive.ai_login/v1", "event": "open_url", "url": "https://claude.ai/oauth/authorize?..." }
  { "event": "need_code" }                      // only if the flow asks for a pasted code; read from stdin
  { "event": "done", "ok": true, "account": "user@example.com", "expires_at": "RFC 3339" }
  ```

- Credentials land where the launcher already stages from, so the existing
  re-stage and access-token-only rules hold; the container still never sees a
  refresh token.
- Refreshing a login made this way is done by hive (the same host-side
  refresh owner), not by the client.
- No token or code is printed, logged or put on a command line.
- `hivectl ai-login claude --status -o json` reports signed-in, expiring or
  expired, for first-run checks and the login hold.
- Advertised as feature `ai_login.claude` in `hivectl capabilities`. Other AI
  tools are out of scope here.

## Why

A contributor who does not use a terminal cannot run `claude` and `/login` on
the host. A browser link is the sign-in people already know, and running it
through hivectl keeps hive the only owner of where Claude Code credentials
live and how they reach the container.

## Fallback it replaced

Forager checks through hivectl whether a host Claude Code sign-in exists. If
not, it shows the exact command to run once (`claude`, then `/login`) and
re-checks when the contributor says they are done. Its expired-login
notification gives the same instruction.

## Done when

- A contributor can sign Claude Code in through a browser link driven by
  hivectl, and a relay then runs with that login.
- The login's status is readable as JSON.
- Verification showed Claude Code can do this headlessly, and the issue
  records the outcome; the fallback above remains for older hives only.
