#!/usr/bin/env bash
# Install a produced Flatpak bundle into a throwaway user installation and
# launch it on a virtual display, asserting what scripts/launch-test.sh
# asserts for the unbundled binary: the app stays up and the background
# --service process appears. Both run as bwrap children of `flatpak run` and
# keep their /app command line, so pgrep on the host can see them.
#
# Runs on the host, never in the packaging container: a real `flatpak
# install` needs the flatpak session helper on the session bus, which the
# pinned image cannot provide (scripts/package-flatpak.sh checks dependencies
# with `flatpak build --runtime` for the same reason). dbus-run-session
# supplies the bus the helper is activated on.
#
# Usage: scripts/flatpak-launch-test.sh <Forager-<arch>.flatpak>
set -euo pipefail

app=io.github.hivecommons.Forager
flathub=https://dl.flathub.org/repo/flathub.flatpakrepo
app_path=/app/bin/forager

if [[ $# -ne 1 || $1 == -* ]]; then
    echo "Usage: $0 <Forager-<arch>.flatpak>" >&2
    exit 2
fi
bundle=$(readlink -f -- "$1")
[[ -s $bundle ]] || { echo "Bundle '$1' is missing or empty." >&2; exit 2; }

for tool in flatpak dbus-run-session Xvfb pgrep; do
    command -v "$tool" > /dev/null || {
        echo "Install $tool on the host to smoke-test a Flatpak bundle." >&2
        exit 2
    }
done

if [[ -z ${FORAGER_FLATPAK_LAUNCH_TEST:-} ]]; then
    # Installing and running the bundle needs a session bus the flatpak
    # session helper can be activated on; re-exec under one. The environment
    # set above travels with the re-exec.
    export FORAGER_FLATPAK_LAUNCH_TEST=1
    exec dbus-run-session -- "$(readlink -f -- "$0")" "$bundle"
fi

work=$(mktemp -d)
pids=()
cleanup() {
    kill "${pids[@]}" 2>/dev/null || true
    # The app and the service it spawns keep the /app path on the host.
    pkill -f -- "$app_path" 2>/dev/null || true
    # Keep the app's own output for the credential scan when asked to.
    if [[ -n ${FORAGER_TEST_LOGS:-} && -f $work/app.log ]]; then
        mkdir -p "$FORAGER_TEST_LOGS"
        cp "$work/app.log" "$FORAGER_TEST_LOGS/flatpak-launch-test-app.log"
    fi
    rm -rf "$work"
}
trap cleanup EXIT

# Keep the installation and the downloaded runtime out of the account
# running the test; both are removed with $work on exit.
export HOME=$work/home
mkdir -m 700 "$HOME"
user_install=${XDG_DATA_HOME:-$HOME/.local/share}/flatpak

flatpak --user remote-add --if-not-exists flathub "$flathub"
flatpak install --user --noninteractive "$bundle"

# The desktop entry is what a launcher starts; a bundle that installs but
# exports none is a first-launch failure no checksum can catch.
test -f "$user_install/exports/share/applications/$app.desktop" || {
    echo 'The installed bundle exported no desktop entry.' >&2
    exit 1
}

mkfifo "$work/display"
Xvfb -displayfd 3 -screen 0 1280x800x24 3> "$work/display" 2> "$work/xvfb.log" &
pids+=($!)
read -r -t 20 display < "$work/display" || { cat "$work/xvfb.log" >&2; echo 'Xvfb did not start.' >&2; exit 1; }
export DISPLAY=:$display

flatpak run --branch=stable "$app" > "$work/app.log" 2>&1 &
run_pid=$!
pids+=("$run_pid")

fail() {
    echo "Flatpak launch test failed: $1" >&2
    cat "$work/app.log" >&2
    exit 1
}

for _ in {1..60}; do
    sleep 1
    kill -0 "$run_pid" 2>/dev/null || fail 'the app exited.'
    pgrep -f -- "$app_path --service" > /dev/null && service_up=1 && break
done
[[ ${service_up:-} ]] || fail 'the background service did not start.'

# Give a late failure a moment to show.
sleep 5
kill -0 "$run_pid" 2>/dev/null || fail 'the app exited.'
pgrep -f -- "$app_path --service" > /dev/null || fail 'the background service exited.'
echo 'Flatpak launch test passed.'
