#!/usr/bin/env bash
# Invoked inside the pinned Linux image after building the app binary.
set -euo pipefail
cd -- "$(dirname -- "$0")/.."

manifest=flatpak/io.github.hivecommons.Forager.yml
app=io.github.hivecommons.Forager
arch=$(flatpak --default-arch)
flathub=https://dl.flathub.org/repo/flathub.flatpakrepo
out=$PWD/target/flatpak-release
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export XDG_RUNTIME_DIR=$work/run
mkdir -m 700 "$XDG_RUNTIME_DIR"
mkdir -p "$out" target/flatpak-tray/{libs,licenses}

# Tauri loads the tray library dynamically. Bundle it and its non-runtime
# dependencies from the same Debian snapshot used to build the application.
libdir=/usr/lib/$(dpkg-architecture -qDEB_HOST_MULTIARCH)
for library in libayatana-appindicator3.so libayatana-appindicator3.so.1 \
    libayatana-indicator3.so.7 libayatana-ido3-0.4.so.0 \
    libdbusmenu-glib.so.4 libdbusmenu-gtk3.so.4; do
    cp -L "$libdir/$library" target/flatpak-tray/libs/
done
for package in libayatana-appindicator3-1 libayatana-indicator3-7 \
    libayatana-ido3-0.4-0 libdbusmenu-glib4 libdbusmenu-gtk3-4; do
    cp "/usr/share/doc/$package/copyright" "target/flatpak-tray/licenses/$package"
done
# The Debian copyright files refer to the texts in common-licenses.
cp /usr/share/common-licenses/{GPL-2,GPL-3,LGPL-2.1,LGPL-3} target/flatpak-tray/licenses/

# Offline, because the screenshot link names a release tag that may not be
# pushed yet.
appstreamcli validate --no-net --explain "flatpak/$app.metainfo.xml"

flatpak --user remote-add --if-not-exists flathub "$flathub"
flatpak-builder --user --install-deps-from=flathub --disable-rofiles-fuse \
    --state-dir="$work/state" --default-branch=stable \
    "$work/build" "$manifest"

# Compose the data a software center shows for the bundle: name, icon, summary
# and description. The image's flatpak-builder can only do this with a tool the
# GNOME SDK lacks, so use the image's appstreamcli between build and export.
# Compose from a staging tree: flatpak-builder has moved the metainfo to
# share/appdata, where appstreamcli finds nothing and still succeeds. Offline,
# because the screenshot link names a release tag that may not be pushed yet.
stage=$work/appstream
mkdir -p "$stage/usr/share/metainfo"
cp -R "$work/build/files/share/applications" "$work/build/files/share/icons" "$stage/usr/share/"
cp "flatpak/$app.metainfo.xml" "$stage/usr/share/metainfo/"
appstreamcli compose --no-net --print-report=short --origin="$app" --components="$app" \
    --data-dir="$work/build/files/share/app-info/xmls" \
    --icons-dir="$work/build/files/share/app-info/icons/flatpak" "$stage"

flatpak-builder --user --export-only --disable-rofiles-fuse \
    --state-dir="$work/state" --repo="$work/repo" --default-branch=stable \
    "$work/build" "$manifest"
bundle="Forager-$arch.flatpak"
flatpak build-bundle --arch="$arch" --runtime-repo="$flathub" \
    "$work/repo" "$out/$bundle" "$app" stable

# The bundle's uncompressed header names each icon it carries for software
# centers. build-bundle leaves them out silently when it finds no composed data.
for icon in icon-64 icon-128; do
    LC_ALL=C grep -aqF "$icon" "$out/$bundle" || {
        echo "$bundle has no $icon: software centers would show no name, icon or description." >&2
        exit 1
    }
done

# Verify that the app's executable and tray library resolve their dependencies
# against the runtime (without the SDK). Run in the build directory with
# --runtime instead of installing: any flatpak install needs a session helper
# on the bus that the packaging container lacks.
# shellcheck disable=SC2016 # Expand the dependency check inside the Flatpak.
flatpak build --runtime "$work/build" sh -ec '
    dependencies=$(ldd /app/bin/forager && ldd /app/lib/libayatana-appindicator3.so.1)
    printf "%s\n" "$dependencies"
    if printf "%s\n" "$dependencies" | grep -q "not found"; then
        exit 1
    fi
'
(cd "$out" && sha256sum "$bundle" > "$bundle.sha256")
