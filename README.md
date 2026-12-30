# Forager

Forager is a Linux desktop app that lets your AI subscription help an open
source project. You choose a project, called a hive, and Forager runs an AI
agent for it in a container on your computer. The agent takes small tasks from
the hive and opens pull requests under your GitHub name.

You see what the agent is working on, and you can pause or stop it at any time.
You also choose how much of your AI quota to keep for yourself.

**Forager is not ready for general use yet.** To try it and tell us what does
not work, follow [Testing Forager](docs/testing.md).

## Install

Forager runs in your browser, served by one program on your computer. There
is no release for general use yet. When a release exists, download the
installer, read it, then run it — nothing runs that you have not looked at:

```sh
curl -fsSL -o install.sh https://raw.githubusercontent.com/hivecommons/forager/main/scripts/install.sh
less install.sh
bash install.sh
```

The script installs Forager in your home folder, without root. It downloads
the release archive and its checksum, and installs nothing unless the
checksum matches.

Run `bash install.sh` again to update; it also refuses a release the
maintainers have withdrawn. Before an update, or before removing Forager,
choose **Quit Forager** in its page: the command stops while the program it
installed still runs, so that no old background service stays behind. A
Forager from a Flatpak or a test build is a separate program with its own
background service, which this command neither stops nor replaces;
[Testing Forager](docs/testing.md) says how to quit and remove it. To remove
the program, with or without your settings:

```sh
bash install.sh --uninstall
bash install.sh --uninstall --keep-settings
```

The command adds Forager to the app menu and registers the `forager://` link
([how it works](docs/browser.md)). Until a release exists, testers can follow
[Testing Forager](docs/testing.md) to run the newest build.

## More

- [Using Forager](docs/using-forager.md)
- [Contributing](CONTRIBUTING.md) and [building it](docs/building.md)
- [Security](SECURITY.md)
