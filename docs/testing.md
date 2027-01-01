# Testing Forager

This page is for people who want to try the newest Forager and say what does
not work. You need no programming tools and no rights on the project.

**Forager is not ready for general use yet.** It has only test releases, and
it is not on Flathub. Expect things to break and to change from one release to
the next. Forager runs in your browser, served by one program on your
computer; the steps below install the newest test release of that program.
If you installed Forager with Homebrew earlier, remove it with
`brew uninstall --cask hivecommons/hive/forager` first. That command only
works while your local copy of the tap still carries the cask. If it fails
with `Cask 'hivecommons/hive/forager' is unavailable`, the tap has dropped
the cask; remove the installed copy with
`brew uninstall --cask --force hivecommons/hive/forager` or, if that also
fails, delete `$(brew --prefix)/Caskroom/forager` by hand.

If you tried Forager as a Flatpak earlier, quit it and remove it first
(`flatpak kill io.github.hivecommons.Forager`, then
`flatpak uninstall io.github.hivecommons.Forager`), so that two Foragers never
run the same relay.

Forager lends your AI tool to a hive: a project that takes help from
contributors' AI tools. An AI agent works on small tasks in a container on
your computer. **Its pull requests and comments are public, under your GitHub
name, and it uses your own AI subscription.** Forager shows you what it will
do, and asks for your agreement, before anything runs.

## What you need

- A Linux desktop, or WSL2, on a 64-bit Intel or AMD computer (`uname -m`
  prints `x86_64`) or an ARM one (`aarch64`), with a current Chrome or
  Firefox.
  Forager does not run natively on macOS or Windows. On Windows, use
  WSL2. Native macOS is planned after the first full release (#956).
  Native Windows has not been decided yet.
- **Podman** (recommended) or **Docker**, working for your own user.
- `curl`. Most distributions have it installed or in their package manager.
- A **GitHub account**: Forager signs you in with it when it first starts.
  The **GitHub CLI**, `gh`
  ([how to install it](https://github.com/cli/cli#installation)), is needed
  only by the Flatpak steps at the bottom of this page: GitHub gives test
  builds only to people who are signed in.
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

1. Sign in to GitHub when Forager first starts, unless `gh` has signed you
   in already: its Welcome page shows a short code to type at
   `github.com/login/device`
   ([the sign-in step](getting-started.md#1-setup-checks)).

2. Install the newest test release. The command installs Forager in your
   home folder, without root, and installs nothing unless the program's
   checksum matches and its signature shows that this repository's release
   workflow built it. The README's install command takes only full releases,
   so name the test release:

   ```sh
   curl -fsSL https://raw.githubusercontent.com/hivecommons/forager/v2027.1.0-rc/scripts/install.sh | FORAGER_RELEASE_URL=https://github.com/hivecommons/forager/releases/download/v2027.1.0-rc bash
   ```

   The script says what it installed. It also adds Forager to your app menu
   and registers the `forager://` link ([how it works](browser.md)).

3. Start Forager from the app menu, or run `forager-web`. If the terminal says
   "command not found", log out and in once, or use `~/.local/bin/forager-web`.
   Forager opens a tab in your browser. Without a desktop it prints an
   address to open instead; the address works once, for one minute.

The tab opens at the Welcome screen, which checks what it needs, until you
have agreed to the consent statement; after that, every start opens at
**Status** instead. When hivectl is missing, choose **Download and install
hivectl** on the Welcome screen, or, from Status, choose **Open setup
checklist** to reach the same screen. The steps after that are in
[Getting started](getting-started.md).

If you use agy, you sign in to Google after the first start:
[Signing in to agy](getting-started.md#signing-in-to-agy).

## Each time you test

A newer test release is announced on the
[releases page](https://github.com/hivecommons/forager/releases). To update:

1. In Forager, choose **Quit Forager** and wait until it has quit. Closing the
   tab is not enough: Forager goes on in the background, and the install
   command refuses to run while Forager still runs, so that no old background
   service stays behind.
2. Run the install command again, with the new release's tag in place of
   `v2027.1.0-rc`. It cannot tell a release the maintainers have withdrawn, so
   check the releases page for a withdrawn note before updating.
3. Start Forager: the tab opens at **Status**, as on every start after the
   first. Use it as you would anyway, and look at what has changed.
4. Report what you notice.

Also try a link: with Forager running, and again with it quit, open
`forager://hive/<the hive's address>` from a page or with
`xdg-open 'forager://hive/<address>'`. It opens Forager at that hive on the
Hives page and joins nothing.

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

When Forager does not open, or you would rather report from GitHub:

1. Look in the [open issues](https://github.com/hivecommons/forager/issues)
   for the same problem. If it is there, add what you saw as a comment.
2. If not, open a [bug report or an
   idea](https://github.com/hivecommons/forager/issues/new/choose), one for
   each problem.
3. Say what you did, what you saw and what you expected. A screenshot helps.
4. Say which release you installed (for example `v2027.1.0-rc`), your
   distribution, your browser and whether you use WSL2.
5. If something failed, add the lines of the log from that time. The Feedback
   page can add them for you.

**Issues are public.** Before you post, look through the log and the
screenshot for anything private. Never post a sign-in code, a sign-in address
or a token. Report a security problem
[privately](https://github.com/hivecommons/forager/blob/main/SECURITY.md)
instead.

For questions, use the [Discord](https://hivecommons.dev/discord).

## When something goes wrong

- **"gh is not signed in"**, from `forager-test` (the Flatpak tester): run
  `gh auth login`.
- **"Forager is running"** from the install command: choose **Quit Forager**
  in its page, then run the command again.
- **The install command says the signature or checksum does not match**:
  nothing was installed. Run it again; if it fails again, report it.
- **The first start takes long**: it downloads about 2 GB. The Status page
  says so, and later starts are quick.
- **Forager needs attention**: the Status page says why. Search for that
  sentence in [Troubleshooting](troubleshooting.md), which says what to do.

## Remove it

Choose **Quit Forager** first, then remove the program. This takes its
settings too; add `--keep-settings` to keep them:

```sh
curl -fsSL https://raw.githubusercontent.com/hivecommons/forager/v2027.1.0-rc/scripts/install.sh | bash -s -- --uninstall
```

This leaves hivectl in `~/.local/bin`, the hives you joined in
`~/.config/hive`, and the container image.

## A build of the newest code (Flatpak)

Between releases, `forager-test` installs the Flatpak that CI builds from
`main`, in a separate program with its own background service. It needs
**Flatpak** and `gh`, an x86_64 computer, and the GNOME runtime from Flathub
(`flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo`;
Forager itself is not on Flathub). Quit and remove one of the two Foragers
before you use the other.

```sh
mkdir -p ~/.local/bin
curl -fsSL https://raw.githubusercontent.com/hivecommons/forager/main/scripts/forager-test -o ~/.local/bin/forager-test
chmod +x ~/.local/bin/forager-test
forager-test update
```

| Command | What it does |
|---|---|
| `forager-test update` | Installs the newest build, if there is one, and starts Forager |
| `forager-test status` | Says which build you have, which is the newest, and what it adds |
| `forager-test run` | Starts Forager |
| `forager-test stop` | Stops Forager's window and background service |
| `forager-test info` | Prints what to paste into a bug report |
| `forager-test logs` | Prints the end of today's log |

When a relay is still running, `forager-test` does not stop Forager, so that no
task is lost. Quit Forager in its window first, then run the command again. If
that does not work, add `--force`: Forager stops, and a relay that is running
goes on and uses your quota. All of these builds have the same version number,
so paste what `forager-test info` prints into a report. To remove it:

```sh
flatpak uninstall --user --delete-data io.github.hivecommons.Forager
rm -rf ~/.local/bin/forager-test ~/.local/state/forager-test ~/.cache/forager-test
```
