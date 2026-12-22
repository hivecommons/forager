#!/usr/bin/env bash
# Start the built app on a virtual display. Fail if it exits or does not start
# its background service. Runs inside the build container.
set -euo pipefail

app=$(cd -- "$(dirname -- "$0")/.." && pwd)/target/release/forager
work=$(mktemp -d)
pids=()
cleanup() {
  kill "${pids[@]}" 2>/dev/null || true
  # The app starts the service as a process of its own.
  pkill -f -- "^$app --service" 2>/dev/null || true
  # Keep the app's own output for the credential scan when asked to.
  if [[ -n ${FORAGER_TEST_LOGS:-} && -f $work/app.log ]]; then
    mkdir -p "$FORAGER_TEST_LOGS"
    cp "$work/app.log" "$FORAGER_TEST_LOGS/launch-test-app.log"
  fi
  rm -rf "$work"
}
trap cleanup EXIT

export HOME=$work/home XDG_RUNTIME_DIR=$work/run
mkdir -m 700 "$HOME" "$XDG_RUNTIME_DIR"

mkfifo "$work/display"
Xvfb -displayfd 3 -screen 0 1280x800x24 3> "$work/display" 2> "$work/xvfb.log" &
pids+=($!)
read -r -t 20 display < "$work/display" || { cat "$work/xvfb.log" >&2; echo 'Xvfb did not start.' >&2; exit 1; }
export DISPLAY=:$display

"$app" > "$work/app.log" 2>&1 &
app_pid=$!
pids+=("$app_pid")

fail() {
  echo "Launch test failed: $1" >&2
  cat "$work/app.log" >&2
  exit 1
}

for _ in {1..30}; do
  sleep 1
  kill -0 "$app_pid" 2>/dev/null || fail 'the app exited.'
  [[ -S $XDG_RUNTIME_DIR/forager/socket ]] && service_up=1 && break
done
[[ ${service_up:-} ]] || fail 'the background service did not start.'

# Give a late failure a moment to show.
sleep 5
kill -0 "$app_pid" 2>/dev/null || fail 'the app exited.'
pgrep -f -- "^$app --service" > /dev/null || fail 'the background service exited.'

# The service has no window, so nothing but itself ends its process: after
# its shutdown signal it must be gone (or waiting to be reaped) within ten
# seconds.
service_pid=$(pgrep -f -- "^$app --service" | head -n 1)
kill -INT "$service_pid"
for _ in {1..10}; do
  sleep 1
  state=$(awk '{print $3}' "/proc/$service_pid/stat" 2>/dev/null || true)
  [[ -z $state || $state == Z ]] && service_exited=1 && break
done
[[ ${service_exited:-} ]] || fail 'the background service did not exit after its shutdown signal.'
echo 'Launch test passed.'
