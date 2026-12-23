# Relay holds: report an expired login to the hub, and hold when no quota reading is available

**Hive issue:** [hivecommons/hive#24538](https://github.com/hivecommons/hive/issues/24538) — landed (issue closed)

**Design-table rows:** "The relay telling the hive about an expired login" and
"Holding work by default when no quota reading is available". Both extend the
relay's existing holds; hive may file them as two issues.

## Summary

1. When the relay's login hold starts or ends, it tells the hub with the same
   kind of frame it already sends for quota holds, and it reports the hold in
   its status with which login expired.
2. A relay with no usable route to a quota reading (`unprovisioned`) holds
   work by default instead of admitting it unprotected, with an explicit
   opt-out.

## Today

- **Login hold.** When the CLI shows a login wall ("Login expired · Please run
  /login") for `LOGIN_WALL_GRACE_TICKS` progress ticks, the relay hands the
  task back as an `environment` failure, stops sending `ready`, declines
  pushed work and probes until the wall is gone
  ([`bin/contributor-relay.js:3292-3330`](https://github.com/hivecommons/hive/blob/174bef3a02eafa63c2fb2f84aaa4d221f9386d90/bin/contributor-relay.js#L3292-L3330)).
  The hub is not told: the relay's quota holds are reported with
  `quota_hold_v1`, but "the expired-CLI-login hold is not reported this way
  yet" ([`src/docs/contributor-relay.md`, "A held relay tells the hub"](https://github.com/hivecommons/hive/blob/174bef3a02eafa63c2fb2f84aaa4d221f9386d90/src/docs/contributor-relay.md#a-held-relay-tells-the-hub-quota_hold_v1)).
  So the hub counts the relay as available cover for a lane nobody is working.
- **No quota reading.** `unprovisioned` "means there is no usable route to a
  reading: work is admitted without quota protection, with a warning"; a
  configured reading that is missing, malformed, unknown or stale holds
  ([`src/docs/contributor-relay.md:416-420`](https://github.com/hivecommons/hive/blob/174bef3a02eafa63c2fb2f84aaa4d221f9386d90/src/docs/contributor-relay.md#L416-L420)).

## Proposed contract

### Login hold reported to the hub

A hub advertising `login_hold_v1` receives:

```jsonc
{ "type": "login_hold", "seq": 12, "state": "held", "login": "ai_tool | github", "backend": "claude" }
{ "type": "login_hold", "seq": 13, "state": "released" }
```

- Same rules as `quota_hold`: sent once per transition per connection,
  re-stated after `auth_ok`, before the `ready` that follows a release. The hub
  records it on the connection and does not count a held relay as cover. It
  changes no lease or assignment.
- An expired GitHub token (a 401 from GitHub through the relay's `gh` use) is
  the same hold with `"login": "github"`.
- The relay's status (`relay-status.json` today, `hivectl relay status`
  later) carries `reason: "login_expired"` and `login: "ai_tool" | "github"`
  while held, so a local client can tell the contributor which sign-in to
  renew.
- A hub without `login_hold_v1` never receives the frame; behaviour is as
  today.

### Hold when no quota reading is available

- The default for `unprovisioned` becomes **hold**, with the hold reason
  `quota_unmeasurable` in status and in the `quota_hold` frame.
- A contributor who knowingly wants to run unprotected opts out with a
  setting such as `HIVE_CONTRIBUTOR_QUOTA_UNPROVISIONED=admit` (or
  `just contribute-quota continue-until-reset`, which already exists for other
  holds). The startup warning stays.
- API-key logins that the publisher already reports as `available` with no
  windows are unaffected.

## Why

The hub cannot plan around a contributor it thinks is working: it withholds
resident-agent kicks for a lane that is actually stalled on a login nobody is
there to renew. And admitting work with no reading is the one case where the
relay's quota protection silently does nothing; a contributor lending their
subscription expects "when unsure, stop".

## Fallback it replaced

- **Login hold:** Forager reads the hold from relay status and notifies the
  contributor with which login to renew; the hive still counts the relay until
  this lands.
- **Unprovisioned quota:** Forager never starts a relay whose status reports
  `unprovisioned` and shows "quota can't be measured" instead. A relay started
  outside Forager is unaffected.

## Done when

- A login hold is reported with `login_hold` to a hub that advertises it, and
  the hub stops counting that relay as cover until it is released.
- Relay status names the expired login.
- An `unprovisioned` relay holds by default, says why, and runs unprotected
  only after an explicit opt-out.
