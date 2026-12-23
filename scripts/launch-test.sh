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
service_pid=$(pgrep -f -- "^$app --service" | head -n 1)

# A newer Forager window replaces a running service: its Hello makes the
# service hand its task back, let go of the socket and end its process, so
# the new window can start its own.
proto=$(grep -o "^pub const PROTOCOL_VERSION: u32 = [0-9]\+" \
  "$(dirname -- "$0")/../crates/forager-core/src/protocol.rs" | grep -o "[0-9]\+$") \
  || fail 'cannot read the protocol version.'
reply=$(node -e '
  const net = require("net");
  const fs = require("fs");
  const dir = process.env.XDG_RUNTIME_DIR + "/forager";
  const token = fs.readFileSync(dir + "/token", "utf8").trim();
  const hello = JSON.stringify({type: "Hello", version: Number(process.argv[1]) + 1, token});
  const sock = net.connect(dir + "/socket", () => sock.write(hello + "\n"));
  const give_up = setTimeout(() => {
    process.stderr.write("no answer from the service\n");
    process.exit(1);
  }, 10000);
  sock.on("data", data => {
    process.stdout.write(data.toString());
    clearTimeout(give_up);
    sock.destroy();
  });
  sock.on("error", error => {
    process.stderr.write(String(error) + "\n");
    process.exit(1);
  });
' "$proto") || fail 'the service did not answer a newer window.'
[[ $reply == *VersionMismatch* ]] || fail "the service did not refuse a newer window: $reply"
for _ in {1..10}; do
  sleep 1
  state=$(awk '{print $3}' "/proc/$service_pid/stat" 2>/dev/null || true)
  [[ -z $state || $state == Z ]] && taken_over=1 && break
done
[[ ${taken_over:-} ]] || fail 'the service did not exit after a newer window took it over.'

# The service has no window, so nothing but itself ends its process: after
# its shutdown signal it must be gone (or waiting to be reaped) within ten
# seconds. The replacement coming up at all shows the old service gave
# its socket up.
#
# The window that is still running starts the replacement itself once it
# sees the service go, so wait for that one; starting a second service by
# hand would lose the lock to it and exit.
for _ in {1..30}; do
  sleep 1
  kill -0 "$app_pid" 2>/dev/null || fail 'the app exited.'
  if [[ -S $XDG_RUNTIME_DIR/forager/socket ]]; then
    service_pid=$(pgrep -f -- "^$app --service" | head -n 1 || true)
    [[ -n $service_pid ]] && replacement_up=1 && break
  fi
done
[[ ${replacement_up:-} ]] || fail 'the replacement service did not start.'
kill -INT "$service_pid"
for _ in {1..10}; do
  sleep 1
  state=$(awk '{print $3}' "/proc/$service_pid/stat" 2>/dev/null || true)
  [[ -z $state || $state == Z ]] && service_exited=1 && break
done
[[ ${service_exited:-} ]] || fail 'the background service did not exit after its shutdown signal.'
echo 'Launch test passed.'
