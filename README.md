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

The supported way to install Forager and get updates is the hivecommons
[Homebrew tap](https://github.com/hivecommons/homebrew-hive). It has a
pre-release so far. You need a Linux desktop with
[Homebrew](https://brew.sh) and Flatpak. Bluefin has both. Fedora Workstation
has Flatpak; on Ubuntu, install the `flatpak` package too.

```sh
brew install --cask hivecommons/hive/forager
```

Forager is then in your app list. If it is not there yet, log out and in once,
or start it with `flatpak run io.github.hivecommons.Forager`.

To update, choose **Quit Forager**, then run
`brew update && brew upgrade --cask hivecommons/hive/forager`. To remove it, choose
**Quit Forager**, then run `brew uninstall --cask hivecommons/hive/forager`.

Forager is not on Flathub. Submitting it there is a later step that the owner
does by hand; see [Forager on Flathub](docs/flathub.md).

## More

- [Using Forager](docs/using-forager.md)
- [Contributing](CONTRIBUTING.md) and [building it](docs/building.md)
- [Security](SECURITY.md)
