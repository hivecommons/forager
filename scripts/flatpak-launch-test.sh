#!/usr/bin/env bash
# Install the packaged Flatpak bundle and launch it on a virtual display.
# Fail if the app exits or does not start its background service. Unlike
# scripts/launch-test.sh, which starts the unbundled binary inside the build
# container, this runs on the build host, outside the packaging container:
# installing and launching a Flatpak needs a session helper on the system
# bus that the container lacks (see the comment in package-flatpak.sh).
set -euo pipefail

root=$(cd -- "$(dirname -- "$0")/.." && pwd)
app=io.github.hivecommons.Forager
arch=$(flatpak --default-arch)
flathub=https://dl.flathub.org/repo/flathub.flatpakrepo
bundle=$root/target/flatpak-release/Forager-$arch.flatpak
work=$(mktemp -d)
pids=()
cleanup() {
  kill "${pids[@]}" 2>/dev/null || true
  # The Flatpak sandbox shares the host PID namespace, so the app and its
  # service are stopped like any other process of this user.
  pkill -f -- '^/app/bin/forager' 2>/dev/null || true
  # Keep the app's own output for the credential scan when asked to.
  if [[ -n ${FORAGER_TEST_LOGS:-} && -f $work/app.log ]]; then
    mkdir -p "$FORAGER_TEST_LOGS"
    cp "$work/app.log" "$FORAGER_TEST_LOGS/flatpak-launch-test-app.log"
  fi
  rm -rf "$work"
}
trap cleanup EXIT

for tool in flatpak Xvfb dbus-run-session pgrep node; do
  command -v "$tool" >/dev/null || {
    echo "Install $tool to launch-test the Flatpak bundle." >&2
    exit 2
  }
done
test -s "$bundle" || {
  echo "No bundle at $bundle; run ./scripts/build-linux.sh --flatpak first." >&2
  exit 2
}

# A private home keeps the --user installation local to this run.
export HOME=$work/home
mkdir -m 700 "$HOME"
# flatpak mounts the user's runtime directory into the sandbox; use the
# host's when it is usable, otherwise provide one.
if [[ -z ${XDG_RUNTIME_DIR:-} || ! -d ${XDG_RUNTIME_DIR:-} || ! -w ${XDG_RUNTIME_DIR:-} ]]; then
  XDG_RUNTIME_DIR=$work/run
  mkdir -m 700 "$XDG_RUNTIME_DIR"
  export XDG_RUNTIME_DIR
fi

flatpak --user remote-add --if-not-exists flathub "$flathub"
flatpak --user install --noninteractive "$bundle"

mkfifo "$work/display"
Xvfb -displayfd 3 -screen 0 1280x800x24 3> "$work/display" 2> "$work/xvfb.log" &
pids+=($!)
read -r -t 20 display < "$work/display" || { cat "$work/xvfb.log" >&2; echo 'Xvfb did not start.' >&2; exit 1; }
export DISPLAY=:$display

# The session bus carries the portals and notifications the sandbox uses.
dbus-run-session -- flatpak run "$app" > "$work/app.log" 2>&1 &
launcher_pid=$!
pids+=("$launcher_pid")

fail() {
  echo "Flatpak launch test failed: $1" >&2
  cat "$work/app.log" >&2
  exit 1
}

# The service is up only when its socket accepts a connection — the proof
# the window itself waits for (ensure_service_running in
# crates/forager-core/src/service/runtime.rs polls a connect to this
# socket). A process named like the service can exist before the socket is
# bound, and a socket file left by a crashed service accepts nothing, so
# connect instead of only looking. The sandbox has a runtime directory of its
# own, /run/user/<uid> whatever the host's is, so the socket is reached
# through the service's view of the file system. Connecting and closing
# without a Hello is what the app's own readiness poll does.
socket_up() {
  local pid socket
  pid=$(pgrep -o -f -- '^/app/bin/forager --service') || return 1
  socket=/proc/$pid/root/run/user/$(id -u)/forager/socket
  [[ -S $socket ]] || return 1
  node -e '
    const net = require("net");
    const sock = net.connect(process.argv[1]);
    const giveUp = setTimeout(() => process.exit(1), 2000);
    sock.on("connect", () => { clearTimeout(giveUp); sock.destroy(); });
    sock.on("error", () => process.exit(1));
  ' "$socket"
}

for _ in {1..60}; do
  sleep 1
  kill -0 "$launcher_pid" 2>/dev/null || fail 'the app exited.'
  pgrep -f -- '^/app/bin/forager --service' > /dev/null && socket_up && service_up=1 && break
done
if [[ -z ${service_up:-} ]]; then
  if pgrep -f -- '^/app/bin/forager --service' > /dev/null; then
    fail 'the background service started but its socket never accepted a connection.'
  fi
  fail 'the background service did not start.'
fi

# Give a late failure a moment to show.
sleep 5
kill -0 "$launcher_pid" 2>/dev/null || fail 'the app exited.'
pgrep -f -- '^/app/bin/forager --service' > /dev/null || fail 'the background service exited.'
socket_up || fail 'the background service socket stopped accepting connections.'

# The service has no window, so nothing but itself ends its process: after
# its shutdown signal it must be gone (or waiting to be reaped) within ten
# seconds.
service_pid=$(pgrep -f -- '^/app/bin/forager --service' | head -n 1)
kill -INT "$service_pid"
for _ in {1..10}; do
  sleep 1
  state=$(awk '{print $3}' "/proc/$service_pid/stat" 2>/dev/null || true)
  [[ -z $state || $state == Z ]] && service_exited=1 && break
done
[[ ${service_exited:-} ]] || fail 'the background service did not exit after its shutdown signal.'
echo 'Flatpak launch test passed.'
