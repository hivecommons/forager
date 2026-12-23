# Record which client a contributor registered through

**Hive issue:** [hivecommons/hive#24544](https://github.com/hivecommons/hive/issues/24544) — landed (issue closed)

**Design-table row:** "Hive recording which client a contributor registered
through".

## Summary

Let a registration name the client it came from, record it on the
contributor, and let the hive owner see how many contributors joined through
each client.

## Today

- Registration is `POST /api/contribute/register` with only
  `{"github_username": "..."}`, deliberately unauthenticated and without a
  token ([`src/pkg/hivectl/contribute.go:48-80`](https://github.com/hivecommons/hive/blob/174bef3a02eafa63c2fb2f84aaa4d221f9386d90/src/pkg/hivectl/contribute.go#L48-L80)).
- The hub cannot tell a registration made by `just contribute-setup`, by
  `hivectl`, or by any other tool.

## Proposed contract

- The register body accepts an optional `client` object:

  ```json
  { "github_username": "octocat",
    "client": { "name": "forager", "version": "0.1.0" } }
  ```

  `name` is a short lowercase identifier (`[a-z0-9-]{1,32}`), `version` free
  text up to 32 characters. Unknown or malformed values are stored as
  `unknown`, never rejected, so registration cannot fail because of them.
- hivectl gains `--client-name` / `--client-version` (or environment variables
  `HIVE_CLIENT_NAME`, `HIVE_CLIENT_VERSION`) on the commands that register,
  and sends `hivectl` by default.
- The hub stores the first registration's client on the contributor record
  and never overwrites it. It is shown to the hive owner as a count per client
  over a period (for example in the contributors view or
  `/api/contribute/stats`), not per person to other contributors.
- This is self-reported and only a measurement: it changes no trust, tier or
  admission decision.

## Why

Forager's success is measured by how many new contributors join through it
on hives that adopt it. Hive owners also benefit from knowing which onboarding
paths bring contributors.

## Fallback it replaced

None: without it, neither Forager nor the hive can tell which contributors
joined through Forager, and that success measure goes unmeasured. Forager
collects no usage telemetry of its own to make up for it.

## Done when

- A registration can carry a client name and version, stored on the
  contributor without ever failing the registration.
- hivectl can pass them through.
- The hive owner can see counts per client.
