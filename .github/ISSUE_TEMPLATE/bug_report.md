---
name: Bug report
about: Report something that is not working
labels: bug
---

> **Security vulnerability?** Please do not file it here. Report it
> privately as described in
> [SECURITY.md](https://github.com/hivecommons/forager/blob/main/SECURITY.md).

## Description

<!-- A clear description of the bug. -->

## Steps to reproduce

1.
2.
3.

## Expected behavior

## Actual behavior

## What the app showed

- State (working, paused, idle, needs attention, not connected):
- Reason text or code, if one was shown (see [docs/troubleshooting.md](/docs/troubleshooting.md) for the codes):
- Log files attached (`~/.local/state/forager/forager.log.<date>`, see [diagnostics](/docs/troubleshooting.md#diagnostics)):

## Environment

- Forager version:
  <!-- How to find it: with a Flatpak install, run
       `flatpak info io.github.hivecommons.Forager` and report the Version
       line. With the unbundled binary built from a checkout, report the
       `version` under [workspace.package] in Cargo.toml plus the commit you
       built from (`git rev-parse HEAD` in the checkout). -->
- Linux distribution and version:
- Desktop environment / display server:
- Log file for the day of the bug, from `~/.local/state/forager` (Flatpak:
  `~/.var/app/io.github.hivecommons.Forager/state/forager`):
