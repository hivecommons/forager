# Forager

Forager lets your AI subscription help an open source project. You choose a
project, called a hive, and Forager runs an AI agent for it in a container on
your computer. The agent takes small tasks from the hive and opens pull
requests under your GitHub name.

Forager's pages run in your browser, served by one program on your Linux
computer. The desktop window is the other front-end over the same background
service, and it is being retired (#798, #805). For how the browser version
works, see [Forager in the browser](docs/browser.md).

You see what the agent is working on, and you can pause or stop it at any time.
You also choose how much of your AI quota to keep for yourself.

**Forager is not ready for general use yet.** To try it and tell us what does
not work, follow [Testing Forager](docs/testing.md).

## Install

There is no release for general use yet. When a release exists, install it
with:

```sh
curl -fsSL https://github.com/hivecommons/forager/releases/latest/download/install.sh | bash
```

The script installs Forager in your home folder, without root. It installs
nothing unless the program's checksum matches and its signature shows that
this repository's release workflow built it. The signature is checked with
[cosign](https://github.com/sigstore/cosign): yours if you have version 3 or
later, and otherwise one the script downloads (about 140 MB), checks and
does not keep.

The command fetches the script from the same release as the program, not
from the `main` branch: the release workflow publishes `install.sh` with a
checksum and a signature, as it does the program. To read and check the
script before you run it:

```sh
base=https://github.com/hivecommons/forager/releases/latest/download
curl -fsSL --remote-name-all "$base/install.sh" "$base/install.sh.sha256" "$base/install.sh.sigstore.json"
sha256sum --check install.sh.sha256
cosign verify-blob --bundle install.sh.sigstore.json \
  --certificate-identity-regexp '^https://github\.com/hivecommons/forager/\.github/workflows/release\.yml@refs/tags/v' \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com install.sh
bash install.sh
```

Run the command again to update; it also refuses a release the
maintainers have withdrawn. Before an update, or before removing Forager,
choose **Quit Forager** in its page: the command stops while the program it
installed still runs, so that no old background service stays behind. A
Forager from a Flatpak or a test build is a separate program with its own
background service, which this command neither stops nor replaces;
[Testing Forager](docs/testing.md) says how to quit and remove it. To remove
the program, with or without your settings:

```sh
curl -fsSL https://github.com/hivecommons/forager/releases/latest/download/install.sh | bash -s -- --uninstall
curl -fsSL https://github.com/hivecommons/forager/releases/latest/download/install.sh | bash -s -- --uninstall --keep-settings
```

The command adds Forager to the app menu and registers the `forager://` link
([how it works](docs/browser.md)). Until a release exists, testers can follow
[Testing Forager](docs/testing.md) to run the newest build.

## More

- [Using Forager](docs/using-forager.md)
- [Installing it by hand](docs/browser.md#installing-it-by-hand), without the script
- [Contributing](CONTRIBUTING.md) and [building it](docs/building.md)
- [Security](SECURITY.md)
