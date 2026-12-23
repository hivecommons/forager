# hivectl: accept a GitHub sign-in made by another client

**Hive issue:** [hivecommons/hive#24539](https://github.com/hivecommons/hive/issues/24539) — landed (issue closed)

**Design-table row:** "A hivectl input for a GitHub sign-in made by Forager".

## Summary

Let the contributor flow (`hivectl hives add`/registration, `hivectl
contribute login`, and the relay launch) take a GitHub user token from
standard input instead of requiring the GitHub CLI (`gh`) to be installed and
signed in, and store it where the relay already reads its GitHub credentials.

## Today

- The contributor's GitHub identity and token come only from `gh`:
  `GitHubLogin` runs `gh api user` and `GitHubToken` runs `gh auth token`,
  and both fail with "sign in with: gh auth login --web --scopes repo,read:org"
  ([`src/pkg/hivectl/contribute.go:205-235`](https://github.com/hivecommons/hive/blob/174bef3a02eafa63c2fb2f84aaa4d221f9386d90/src/pkg/hivectl/contribute.go#L205-L235)).
  `--github-user` can override the login name, but not the token.
- The container launch mounts or stages the host's `~/.config/gh` into the
  contributor container
  ([`Justfile:2955-2980`](https://github.com/hivecommons/hive/blob/174bef3a02eafa63c2fb2f84aaa4d221f9386d90/Justfile#L2955-L2980)).
- `hivectl github token set --stdin` already shows the safe input pattern
  (stdin only, echo off on a terminal, no token on the command line, scrubbed
  from errors), but it rotates the hub *operator's* token, not a contributor's
  ([`src/pkg/hivectl/commands/github_token.go:85-120`](https://github.com/hivecommons/hive/blob/174bef3a02eafa63c2fb2f84aaa4d221f9386d90/src/pkg/hivectl/commands/github_token.go#L85-L120)).

## Proposed contract

- A new `hivectl contribute github-sign-in --stdin [-o json]` reads one
  GitHub user access token (an OAuth device- or web-flow token with the
  scopes `gh auth login` asks for today: `repo`, `read:org`) from stdin, using
  the same reading and scrubbing rules as `github token set`.
- hivectl verifies it with `GET https://api.github.com/user`, checks the
  scopes, and stores it owner-only (`0600`) in the contributor config
  directory, in a form the relay launch hands to the container exactly as it
  hands over `gh`'s credentials today (for example a `hosts.yml` under a
  hive-owned `gh` config directory, so the in-container `gh` finds it
  unchanged).
- `GitHubLogin`/`GitHubToken` use the stored sign-in when present and fall
  back to `gh` otherwise. An expired or revoked stored token is reported as
  the GitHub login hold (see [login-and-quota-holds.md](login-and-quota-holds.md)).
- JSON result: `{ "ok": true, "login": "octocat", "scopes": ["repo","read:org"], "expires_at": null }`.
  The token never appears in output, logs, process arguments or environment
  dumps.
- `hivectl contribute github-sign-out` removes it.
- Advertised as feature `github.sign_in_stdin` in `hivectl capabilities`.

## Why

Requiring the GitHub CLI and a terminal sign-in is the largest step for a
contributor who does not use a terminal. A desktop client can run GitHub's
browser sign-in itself, but has nowhere safe to hand the result: writing into
`gh`'s own config would make it a second, unsupported writer of another tool's
files. One stdin input keeps hivectl the only owner of hive's credential
storage.

## Fallback it replaced

Forager requires a GitHub CLI sign-in: its first-run checks detect a missing
one through hivectl and tell the contributor to install `gh` and sign in,
which needs a terminal once.

## Done when

- A machine without `gh` can register, log in and run a relay with a token
  given on stdin.
- The token is stored `0600`, verified before saving, and never printed.
- With `gh` present and no stored sign-in, behaviour is unchanged.
