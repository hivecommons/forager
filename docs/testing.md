# Testing Forager

This page is for people who want to try the newest Forager and say what does
not work. You need no programming tools and no rights on the project.

**Forager is not ready for general use yet.** It has only a pre-release, and
it is not on Flathub. Expect things to break and to change from one build to
the next. The steps below install the newest build instead. If you installed
Forager with Homebrew earlier, remove it with
`brew uninstall --cask hivecommons/hive/forager` first. That command only
works while your local copy of the tap still carries the cask. If it fails
with `Cask 'hivecommons/hive/forager' is unavailable`, the tap has dropped
the cask; remove the installed copy with
`brew uninstall --cask --force hivecommons/hive/forager` or, if that also
fails, delete `$(brew --prefix)/Caskroom/forager` by hand.

If you also install the Forager program (see the README), quit the Flatpak
and remove it first (`flatpak kill io.github.hivecommons.Forager`, then
`flatpak uninstall io.github.hivecommons.Forager`), so that two Foragers never
run the same relay.

Forager lends your AI tool to a hive: a project that takes help from
contributors' AI tools. An AI agent works on small tasks in a container on
your computer. **Its pull requests and comments are public, under your GitHub
name, and it uses your own AI subscription.** Forager shows you what it will
do, and asks for your agreement, before anything runs.

Every change to Forager gets a test build by itself, usually within a quarter
of an hour. `forager-test` is a small script that installs the newest one,
starts it, and collects what a bug report needs.

## What you need

- A Linux desktop on a 64-bit Intel or AMD computer: `uname -m` prints
  `x86_64`. There are no test builds for ARM.
- **Podman** (recommended) or **Docker**, working for your own user.
- **Flatpak** and `curl`. Most distributions have them installed or in their
  package manager.
- A **GitHub account**, and the **GitHub CLI**, `gh`
  ([how to install it](https://github.com/cli/cli#installation)). GitHub gives
  test builds only to people who are signed in.
- An AI tool: **Claude Code**, installed on your computer, or a Google account
  that can use **agy** (Antigravity). agy itself needs no installation. Or
  **Codex**, installed on your computer and signed in with a ChatGPT account.
  Or a **GitHub Copilot** plan on the GitHub account you use; Copilot itself
  needs no installation. Or **Goose**, installed on your computer and signed in
  with a ChatGPT plan. Or **Oh My Pi**, installed on your computer and signed in
  with a Claude, ChatGPT or GitHub Copilot plan.
  Or **Cline** or **OpenHands**, installed on your computer and set up with an API key.
  Or **Pi**, installed on your computer and signed in to the provider of the
  model you choose. Or an API key of **OpenRouter**, which charges you for
  each task, or of IBM's **Bob**, with a Bob plan or trial. Or your own
  **LiteLLM**, **llm-d** or **vLLM** server.
- About 5 GB of free disk space. The first start downloads about 2 GB.

## Set it up, once

1. Sign in to GitHub, if you have not done so with `gh` before:

   ```sh
   gh auth login
   ```

2. Forager needs the GNOME runtime, a set of shared libraries that Flatpak
   downloads from Flathub. Let Flatpak use Flathub for that. Forager itself is
   not on Flathub and does not come from there:

   ```sh
   flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
   ```

3. Get the script:

   ```sh
   mkdir -p ~/.local/bin
   curl -fsSL https://raw.githubusercontent.com/hivecommons/forager/main/scripts/forager-test -o ~/.local/bin/forager-test
   chmod +x ~/.local/bin/forager-test
   ```

4. Install the newest build and start it:

   ```sh
   forager-test update
   ```

   If the terminal says "command not found", log out and in once. If it still
   does, use `~/.local/bin/forager-test` in place of `forager-test`.

Forager then opens on its Welcome page, which checks what it needs. When
hivectl is missing, choose **Download and install hivectl** there. The steps
after that are in [Getting started](getting-started.md).

If you use agy, you sign in to Google after the first start:
[Signing in to agy](getting-started.md#signing-in-to-agy).

## The commands

| Command | What it does |
|---|---|
| `forager-test update` | Installs the newest build, if there is one, and starts Forager |
| `forager-test status` | Says which build you have, which is the newest, and what it adds |
| `forager-test run` | Starts Forager |
| `forager-test stop` | Stops Forager's window and background service |
| `forager-test info` | Prints what to paste into a bug report |
| `forager-test logs` | Prints the end of today's log |

## Each time you test

1. In Forager, choose **Quit Forager** and wait until it has quit. Closing the
   window is not enough: Forager goes on in the background.
2. Run `forager-test status` to see what is new, then `forager-test update`.
3. Use Forager as you would anyway, and look at what has changed.
4. Report what you notice.

When a relay is still running, `forager-test` does not stop Forager, so that no
task is lost. It does not stop Forager either when hivectl cannot say whether a
relay is running. Quit Forager in its window first, then run the command again.
If that does not work, add `--force`: Forager stops, and a relay that is running
goes on and uses your quota.

## What to look for

Anything that made you stop and think is worth a report, also when nothing
broke:

- a button that did nothing, or a page you could not get away from;
- an error, or words you did not understand;
- text that is cut off, too small or hard to read, in a small window or with a
  dark theme too;
- something you expected to find and did not.

Good things to try: the first start with nothing set up, joining a second
hive, **Pause** and **No new tasks** while a task runs, **Stop contributing**
and starting again, **Quit Forager** during a task, and restarting the
computer.

## Report what you find

The **Feedback** page, in Forager's sidebar, is the quickest way. It looks for
the same problem in the open issues, can add the versions, the build and the
last lines of the log, and shows all of it before anything is sent. To add a
screenshot, open the issue afterwards and drag the picture in. See
[Sending feedback](getting-started.md#sending-feedback).

When Forager does not open, or you would rather use the browser:

1. Look in the [open issues](https://github.com/hivecommons/forager/issues)
   for the same problem. If it is there, add what you saw as a comment.
2. If not, open a [bug report or an
   idea](https://github.com/hivecommons/forager/issues/new/choose), one for
   each problem.
3. Say what you did, what you saw and what you expected. A screenshot helps.
4. Paste what `forager-test info` prints. All test builds have the same
   version number, and this names yours.
5. If something failed, add the lines of `forager-test logs` from that time.

**Issues are public.** Before you post, look through the log and the
screenshot for anything private. Never post a sign-in code, a sign-in address
or a token. Report a security problem
[privately](https://github.com/hivecommons/forager/blob/main/SECURITY.md)
instead.

For questions, use the [Discord](https://hivecommons.dev/discord).

## When something goes wrong

- **"gh is not signed in"**: run `gh auth login`.
- **"a relay is still running"**: choose **Quit Forager** in the window, then
  run the command again. If you started that relay in a terminal yourself, add
  `--force`: Forager stops, and the relay goes on running and using your
  quota.
- **The first start takes long**: it downloads about 2 GB. The Status page
  says so, and later starts are quick.
- **Forager needs attention**: the Status page says why. Search for that
  sentence in [Troubleshooting](troubleshooting.md), which says what to do.

## Remove it

Choose **Quit Forager** first, then:

```sh
flatpak uninstall --user --delete-data io.github.hivecommons.Forager
rm -rf ~/.local/bin/forager-test ~/.local/state/forager-test ~/.cache/forager-test
```

If you also installed the Forager program (the README's install steps),
remove it with its own uninstall after quitting it. The uninstall takes the
program's settings too; `--keep-settings` keeps them:

```sh
curl -fsSL https://raw.githubusercontent.com/hivecommons/forager/main/scripts/install.sh | bash -s -- --uninstall
```

This leaves hivectl in `~/.local/bin`, the hives you joined in
`~/.config/hive`, and the container image.
