#!/usr/bin/env bash
# Build the Flathub submission manifest from source, inside the pinned image.
# Invoked by scripts/build-linux.sh --flathub after update-flathub-manifest.sh
# has rendered target/flathub/. Flathub compiles applications from source with
# no network during the build; this check proves our manifest does the same,
# with the current checkout standing in for the release tag.
set -euo pipefail
cd -- "$(dirname -- "$0")/.."

manifest=target/flathub/io.github.hivecommons.Forager.json
app=io.github.hivecommons.Forager
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export XDG_RUNTIME_DIR=$work/run
mkdir -m 700 "$XDG_RUNTIME_DIR"

test -f "$manifest"
flatpak --user remote-add --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
flatpak-builder --user --install-deps-from=flathub --disable-rofiles-fuse \
    --state-dir="$work/state" --repo="$work/repo" --default-branch=stable \
    "$work/build" "$manifest"

# The application files the manifest promises must all be installed.
files=$work/build/files
test -x "$files/bin/forager"
test -f "$files/share/applications/$app.desktop"
# flatpak-builder's cleanup stage may move the metainfo to the legacy
# share/appdata/<id>.appdata.xml name, which flatpak still exports; accept both.
test -f "$files/share/metainfo/$app.metainfo.xml" ||
    test -f "$files/share/appdata/$app.appdata.xml"
test -f "$files/share/icons/hicolor/256x256/apps/$app.png"
test -f "$files/share/icons/hicolor/scalable/apps/$app.svg"
test -f "$files/lib/libayatana-appindicator3.so.1"

# Verify that the app's executable and tray library resolve their
# dependencies against the runtime (without the SDK). Run in the build
# directory with --runtime instead of installing: any flatpak install needs
# a session helper on the bus that the packaging container lacks.
# shellcheck disable=SC2016 # Expand the dependency check inside the Flatpak.
flatpak build --runtime "$work/build" sh -ec '
    dependencies=$(ldd /app/bin/forager && ldd /app/lib/libayatana-appindicator3.so.1)
    printf "%s\n" "$dependencies"
    if printf "%s\n" "$dependencies" | grep -q "not found"; then
        exit 1
    fi
'
