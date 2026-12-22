# Getting started: what Forager asks of you

Forager lends your Claude Code subscription to a development hive: it takes
tasks from the hive, runs each one in a container on your computer, and opens
pull requests and comments on GitHub under your name. This page describes what
happens the first time you launch it — what the setup checks look for, how you
join a hive, and what you agree to before any task runs — so you can decide
whether that is for you before installing anything.

For building from source, see the [README](../README.md). For exactly what
Forager touches on your computer and why, see
[Permissions](permissions.md).

## The welcome screen and its four checks

Forager's window opens on a welcome screen that runs four checks and shows a
fix for each one that fails. **Continue** stays unavailable until all four
pass; **Recheck setup** runs them again after you fix something, and **View
Permissions** opens the permissions page. The checks are:

1. **Container runtime.** Every task runs inside a container, never directly
   on your computer. Install Podman (recommended) or Docker, then restart
   Forager.
2. **hivectl.** The hive command-line tool, which Forager uses for profiles
   and relays. Install it from
   [github.com/hivecommons/hive/releases](https://github.com/hivecommons/hive/releases),
   then restart Forager.
3. **GitHub sign-in.** Needed to open pull requests and write comments on
   your behalf. If you are already signed in to the GitHub CLI, Forager uses
   that sign-in. Otherwise the **Sign in to GitHub** button starts a browser
   sign-in: Forager shows a code you enter at
   [github.com/login/device](https://github.com/login/device). The sign-in
   requests the `repo`, `read:org` and `workflow` scopes, and hivectl keeps
   the token in `~/.config/hive/gh/hosts.yml` — it survives a restart.
4. **Claude Code sign-in.** Needed to run AI tasks. The **Sign in to Claude
   Code** button opens a sign-in page in your browser; you paste the code it
   gives you back into Forager. This needs Claude Code installed on your
   computer.

The browser sign-ins depend on hivectl features (`github.sign_in_stdin` for
GitHub, `ai_login.claude` for Claude Code). When either is unavailable, the
welcome screen shows the command-line steps to sign in instead.

## Choosing and joining a hive

After the checks pass, **Continue** takes you to the hive chooser. A hive is a
project that takes help from contributors' AI tools. Forager lists the hives
on a hub — `https://hive.hivecommons.dev` unless `FORAGER_HUB_URL` points it
at another one, such as a hub you host yourself. Each hive is shown with what
it works on and how much open work it has. Some hives ask you to request
access on the hub's page first; joining works once the request is approved.
Joining creates an hivectl profile, so hives you added with hivectl itself
show up too.

## Model and effort

Before you start, you pick the model and the effort level (low, medium, high,
xhigh or max) you will lend. Each hive sets rules — the models it accepts and
the lowest effort it takes — and Forager checks your choice against them. The
Start control stays unavailable until the choice passes, and Forager applies
the hive's rules itself even when the hive's own check answers loosely.

## What Forager will do: the consent statement

Joining a hive takes you to the consent screen. Nothing runs for a hive until
you have read the statement and agreed to it, by ticking a box and pressing
Agree — the box is never ticked for you. The statement, in plain language:

1. An AI agent will run commands on this computer, inside a container that
   Forager starts for each task. It can read and change only what is in that
   container.
2. It opens public pull requests and writes public comments on GitHub under
   your GitHub name. Anyone can see them, and they stay after you stop.
3. Your GitHub and AI tool sign-ins stay on this computer. Forager and
   hivectl pass them to the task's container and never send them to the hive.
4. You can stop at any time: Pause holds the current task, "No new tasks"
   finishes it and takes nothing more, and Quit lets you finish it or hand it
   back now.

You confirm with the words *"I understand, and I agree to let an AI agent work
for this hive on this computer."* The agreement is recorded per hive, in Forager's own
settings file (`~/.config/forager/settings.json`, or the app's private config
directory in the Flatpak build), not in the `~/.config/hive` directory hivectl
uses. To revoke it, remove that hive's entry under `consent_records` in the file.

## After you start

The window switches to the Simple View, which shows the hive, repository,
issue or pull request, how long the task has run and its progress, with Pause
and "No new tasks" always at hand. Forager holds new tasks when your quota
left reaches your reserve, and refuses to start work in the situations the
[README](../README.md#when-forager-refuses-to-start-work) lists.
