#!/usr/bin/env bash
# Start the released form of Forager, one program file, on its own: in an
# empty folder, with a throwaway home and no desktop. Fail when it does not
# start, opens at the wrong page, does not serve its pages, answers without its
# secret, starts twice or leaves something running after a quit. It needs nothing but Bash and the
# basic tools, so that it also runs in a plain image of a distribution.
#   web-launch-test.sh PROGRAM [DIST]
# With DIST, every page in the program is compared with that folder.
# Exit status: 0 when all checks pass, 1 when one fails, 2 on usage errors.
set -euo pipefail

if [[ $# -lt 1 || $# -gt 2 ]]; then
  echo "Usage: $0 PROGRAM [DIST]" >&2
  exit 2
fi
program=$(realpath "$1")
dist=${2:+$(realpath "$2")}
work=$(mktemp -d)
pid=

# The processes of this test's Forager that still run: this program with this
# test's folders, so never a Forager the person runs. A process that has ended
# and waits to be reaped has no command line.
running() {
  local dir words
  for dir in /proc/[0-9]*; do
    words=()
    mapfile -d '' -t words 2>/dev/null <"$dir/cmdline" || continue
    [[ ${words[0]:-} == "$program" ]] || continue
    if grep -qaF "XDG_RUNTIME_DIR=$work/run" "$dir/environ" 2>/dev/null; then echo "${dir#/proc/}"; fi
  done
}

cleanup() {
  local left
  left=$(running)
  # shellcheck disable=SC2086  # one word for each process
  [[ -z $left ]] || kill $left 2>/dev/null || true
  rm -rf "$work"
}
trap cleanup EXIT

fail() {
  echo "Launch test failed: $1" >&2
  # The addresses hold one-time tickets, which stay out of the log.
  sed 's/ticket=[0-9a-f]*/ticket=.../' "$work"/*.log >&2 || true
  exit 1
}

export HOME=$work/home XDG_RUNTIME_DIR=$work/run
unset DISPLAY WAYLAND_DISPLAY FORAGER_UI_DIR XDG_CONFIG_HOME XDG_STATE_HOME XDG_DATA_HOME
mkdir -m 700 "$HOME" "$XDG_RUNTIME_DIR" "$work/empty"
cd "$work/empty"

# The address the program prints in the file $1.
address() { grep -o 'http://127\.0\.0\.1:[0-9]*/open?ticket=[0-9a-f]*' "$1"; }

# Send a request and keep the answer: ask METHOD PATH [HEADER...]. The body
# of a command is in $body.
body=
ask() {
  local method=$1 path=$2
  shift 2
  exec 3<>"/dev/tcp/127.0.0.1/$port" || fail "nothing listens for ${path%%\?*}."
  {
    printf '%s %s HTTP/1.1\r\nHost: 127.0.0.1:%s\r\nConnection: close\r\n' "$method" "$path" "$port"
    if [[ $# -gt 0 ]]; then printf '%s\r\n' "$@"; fi
    printf 'Content-Length: %s\r\n\r\n%s' "${#body}" "$body"
  } >&3
  timeout 20 cat <&3 >"$work/answer" || fail "no whole answer for ${path%%\?*}."
  exec 3>&-
  status=$(head -n 1 "$work/answer" | cut -d ' ' -f 2)
}
content() { sed '1,/^\r$/d' "$work/answer"; }

# Start Forager with the log $1, and wait for the address it prints: $printed.
start() {
  "$program" >"$work/$1" 2>&1 &
  pid=$!
  for _ in {1..60}; do
    address "$work/$1" >/dev/null && break
    kill -0 "$pid" 2>/dev/null || fail 'the program ended.'
    sleep 0.5
  done
  printed=$(address "$work/$1") || fail 'the program printed no address to open.'
  port=${printed#http://127.0.0.1:}
  port=${port%%/*}
}

# Open the address $1 as a browser does, and check that it leads to the page
# $2, which is served. The cookie it gives is in $cookie.
opens_at() {
  local page whole
  ask GET "/open?${1#*\?}"
  [[ $status == 303 ]] || fail "the printed address got $status, not 303."
  cookie=$(sed -n 's/^set-cookie: \([^;]*\);.*/\1/Ip' "$work/answer")
  [[ $cookie == forager=* ]] || fail 'the printed address gave no cookie.'
  page=$(sed -n 's/^location: \([^\r]*\)\r*$/\1/Ip' "$work/answer")
  [[ $page == "$2" ]] || fail "the start opened $page, not $2."
  ask GET "$page" "Cookie: $cookie"
  [[ $status == 200 ]] || fail "$page got $status."
  # The page is kept whole before it is searched: `grep -q` ends at its
  # match, and the sed inside `content`, still writing the page, would be
  # killed by the closed pipe, which `pipefail` would read as this check
  # having failed.
  whole=$(content)
  [[ $whole == *'<title>'* ]] || fail "$page is not a page."
}

# Run the command $1 with the arguments in $body, as a page does.
call() {
  ask POST "/api/invoke/$1" "Cookie: $cookie" 'X-Forager-Request: 1' 'Content-Type: application/json'
  [[ $status == 200 ]] || fail "the command $1 got $status."
  body=
}

# Quit Forager, which ends the program and its background service.
quit() {
  body='{"finishFirst":false,"anyway":false}'
  call quit_forager
  for _ in {1..40}; do
    [[ -n $(running) ]] || break
    sleep 0.5
  done
  [[ -z $(running) ]] || fail 'a Forager process is left after a quit.'
}

# Nobody has agreed to anything in this new home: a start opens Welcome.
start first.log
first=$printed

ask GET /
[[ $status == 403 ]] || fail "a request without the secret got $status, not 403."

opens_at "$first" /first-run.html
ask GET "/open?${first#*\?}"
[[ $status == 403 ]] || fail "the printed address worked twice ($status)."

if [[ -n $dist ]]; then
  while IFS= read -r file; do
    ask GET "/$file" "Cookie: $cookie"
    [[ $status == 200 ]] || fail "/$file got $status."
    content | cmp -s - "$dist/$file" || fail "/$file is not the file that was built."
  done < <(cd "$dist" && find . -path ./prototype -prune -o -type f -printf '%P\n')
fi

body='{}'
call get_state

# A second start opens a tab on the Forager that runs, and ends: at Welcome
# still, and at Status once the person has agreed to the consent statement.
second_start() {
  local second
  timeout 30 "$program" --no-browser >"$work/second.log" 2>&1 || fail 'the second start failed.'
  second=$(address "$work/second.log") || fail 'the second start printed no address.'
  [[ $second == "http://127.0.0.1:$port/"* && $second != "$first" ]] ||
    fail 'the second start did not lead to the Forager that runs.'
  opens_at "$second" "$1"
}
second_start /first-run.html
body='{}'
call consent_statement
statement=$(content | grep -o '"statement":[0-9]*') || fail 'the consent statement has no number.'
body="{$statement}"
call give_consent
second_start /simple-view.html

# A start after a quit remembers it.
quit
start third.log
opens_at "$printed" /simple-view.html
quit
echo 'Launch test passed.'
