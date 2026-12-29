#!/usr/bin/env bash
# The desktop check, as it runs inside the virtual machine: in the GNOME
# session of the logged-in user, started by the session's autostart.
# scripts/desktop-check/run-vm.sh starts the machine; docs/releasing.md says
# what the check shows and what it leaves to a person.
#
# Each line of results.tsv is "<status> <id> <detail>", tab-separated:
#   PASS  seen to work            FAIL  seen not to work (fails the job)
#   INFO  a fact about the desktop  SKIP  could not be checked here
set -u

host=http://10.0.2.2:8000
app=io.github.hivecommons.Forager
flathub=https://dl.flathub.org/repo/flathub.flatpakrepo
bundle_name=Forager-$(uname -m).flatpak
work=$HOME/forager-desktop-check
mkdir -p "$work" "$HOME/Downloads"
cd "$work" || exit 1
exec > guest.log 2>&1
set -x

mark() { curl -fsS -m 10 "$host/mark/$(printf %s "$1" | tr -c 'A-Za-z0-9._-' '-' | cut -c1-80)" || true; }
shot() { curl -fsS -m 60 "$host/shot/$1" || true; }
result() {
  printf '%s\t%s\t%s\n' "$1" "$2" "$(printf %s "$3" | tr '\n\t' '  ')" >> results.tsv
  mark "$1-$2"
}
upload() { [[ -f $1 ]] && curl -fsS -m 300 -T "$1" "$host/upload/$(basename "$1")"; }
finish() {
  set +e
  journalctl --user -b --no-pager 2>/dev/null | tail -n 600 > journal.txt
  logs=$HOME/.var/app/$app/.local/state/forager
  # Plain text, not an archive: the credential scan reads files as they are.
  [[ -d $logs ]] && find "$logs" -type f -exec tail -v -n +1 {} + > app-logs.txt
  for file in results.tsv guest.log journal.txt app-logs.txt a11y-*.txt; do upload "$file"; done
  curl -fsS -m 10 "$host/done"
}
trap finish EXIT

installed() { flatpak info "$app" > /dev/null 2>&1; }
# The window and the service are processes of this user (the sandbox shares
# the host's process ids), as in scripts/flatpak-launch-test.sh. The service
# is up only when its socket accepts a connection, the proof the window
# itself waits for: the sandbox shares the session's runtime directory, so
# the socket is reachable here too (the service falls back to /run/user/<uid>
# without XDG_RUNTIME_DIR, as socket.rs's default_dir does).
service_socket=${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/forager/socket
service_up() {
  pgrep -f -- '^/app/bin/forager --service' > /dev/null || return 1
  [[ -S $service_socket ]] || return 1
  python3 -c '
import socket, sys
try:
    s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    s.settimeout(2)
    s.connect(sys.argv[1])
    s.close()
except OSError:
    sys.exit(1)
' "$service_socket"
}
# The window's command line is "forager", the service's "/app/bin/forager
# --service": count both by their process name.
forager_processes() { pgrep -x forager | wc -l; }
wait_for() { # wait_for <seconds> <command...>
  local left=$1; shift
  until "$@"; do
    (( left-- > 0 )) || return 1
    sleep 1
  done
}
tray_items() {
  gdbus call --session --dest org.kde.StatusNotifierWatcher \
    --object-path /StatusNotifierWatcher --method org.freedesktop.DBus.Properties.Get \
    org.kde.StatusNotifierWatcher RegisteredStatusNotifierItems 2>/dev/null
}
tray_count() { grep -o "'[^']*'" <<< "$1" | wc -l; }
desktop_file() {
  local dir
  for dir in /var/lib/flatpak "$HOME/.local/share/flatpak"; do
    [[ -f $dir/exports/share/applications/$app.desktop ]] &&
      echo "$dir/exports/share/applications/$app.desktop" && return
  done
  return 1
}
# Start Forager from its desktop entry, as its icon in the app list does.
launch() { gio launch "$(desktop_file)" > /dev/null 2>&1 & }

mark session-started
curl -fsS -m 60 -o "$work/a11y.py" "$host/files/a11y.py"
# No screen blanking or lock during the run, and leave the Activities
# overview that GNOME opens after login.
gsettings set org.gnome.desktop.session idle-delay 0
gsettings set org.gnome.desktop.screensaver lock-enabled false
sleep 20
curl -fsS -m 10 "$host/key/esc"
sleep 3
shot desktop-after-login

# --- The desktop as it is ---------------------------------------------------
# shellcheck disable=SC1091
name=$(. /etc/os-release && echo "$PRETTY_NAME")
result INFO desktop "$name, kernel $(uname -r), ${XDG_CURRENT_DESKTOP:-unknown desktop} on ${XDG_SESSION_TYPE:-unknown session type}, $(gnome-shell --version 2>/dev/null)"
if [[ -f /etc/forager-desktop-check/stock.txt ]]; then
  while IFS= read -r line; do result INFO as-installed "$line"; done < /etc/forager-desktop-check/stock.txt
fi
if ! command -v flatpak > /dev/null; then
  result FAIL flatpak 'Flatpak is not installed, so the bundle cannot be installed.'
  exit 1
fi
result INFO flatpak "$(flatpak --version); remotes: $(flatpak remotes --columns=name,options 2>/dev/null | tr '\n' ';')"
handler=$(xdg-mime query default application/vnd.flatpak 2>/dev/null)
result INFO flatpak-file-handler "${handler:-no application is registered to open .flatpak files} ($(gio mime application/vnd.flatpak 2>&1 | tr -s ' \n' ' '))"
if tray_items > /dev/null; then
  result INFO tray-host 'This desktop shows tray icons (a StatusNotifierItem host is on the session bus).'
  tray_host=1
else
  result INFO tray-host 'This desktop shows no tray icons (no StatusNotifierItem host on the session bus).'
  tray_host=
fi
result INFO shell-extensions "$(gnome-extensions list --enabled 2>/dev/null | tr '\n' ' ')"
result INFO container-runtime "podman: $(podman --version 2>/dev/null || echo not installed); docker: $(docker --version 2>/dev/null || echo not installed)"

# --- Download and checksum --------------------------------------------------
bundle=$HOME/Downloads/$bundle_name
curl -fsS -m 600 -o "$bundle" "$host/files/$bundle_name"
curl -fsS -m 60 -o "$bundle.sha256" "$host/files/$bundle_name.sha256"
if (cd "$HOME/Downloads" && sha256sum --check "$bundle_name.sha256"); then
  result PASS checksum "$bundle_name matches its .sha256."
else
  result FAIL checksum "$bundle_name does not match its .sha256."
  exit 1
fi

# --- Install by opening the file, with no terminal --------------------------
# "gio open" does what a double click in Files does: it hands the file to the
# application registered for it. The buttons are then pressed through the
# accessibility interface.
store_minutes=15
pressed=
asks_password() { python3 "$work/a11y.py" dump 2>/dev/null | grep -q 'label: Authentication Required'; }
press_key() { curl -fsS -m 10 "$host/key/$1" > /dev/null; }
if [[ -n $handler ]]; then
  gio open "$bundle"
  sleep 40
  shot store-opened-the-bundle
  python3 "$work/a11y.py" dump > a11y-store.txt 2>&1
  for (( tick = 0; tick < store_minutes * 6; tick++ )); do
    installed && break
    for store in gnome-software Software org.gnome.Software bazaar Bazaar io.github.kolunmi.Bazaar; do
      # "Ignore" answers Fedora's question about third-party repositories
      # with no: the bundle names the repository of its runtime itself.
      for names in 'Ignore' 'Install|Install…|Enable and Install'; do
        IFS='|' read -r -a buttons <<< "$names"
        if said=$(python3 "$work/a11y.py" click "$store" "${buttons[@]}" 2>/dev/null); then
          pressed+="$said; "
          sleep 15
          shot store-after-a-button
        fi
      done
    done
    # The desktop asks for the user's password before it adds the runtime's
    # repository; type it, as the person at the keyboard would.
    if asks_password; then
      shot store-asks-for-the-password
      for key in t e s t e r ret; do press_key "$key"; done
      pressed+='typed the password when the desktop asked for it; '
      sleep 15
    fi
    (( tick % 18 == 17 )) && shot store-installing
    sleep 10
  done
  python3 "$work/a11y.py" dump > a11y-store-end.txt 2>&1
  shot store-at-the-end
  if installed; then
    result PASS store-install "Opening the file started $handler; installed with no terminal (${pressed:-no button needed})."
  else
    result SKIP store-install "Opening the file started $handler, but Forager was not installed after $store_minutes minutes (${pressed:-no button found to press}). See the store screenshots. Installed from the command line instead."
  fi
  asks_password && press_key esc
  gnome-software --quit > /dev/null 2>&1
  flatpak kill io.github.kolunmi.Bazaar > /dev/null 2>&1
else
  result SKIP store-install 'No application is registered to open .flatpak files on this desktop, so there is nothing to open the bundle with. Installed from the command line instead.'
fi
if ! installed; then
  flatpak remote-add --user --if-not-exists flathub "$flathub"
  if flatpak install --user --noninteractive "$bundle"; then
    result PASS command-line-install 'flatpak install --user of the bundle worked; the runtime came from Flathub.'
  else
    result FAIL command-line-install 'flatpak install --user of the bundle failed.'
    exit 1
  fi
fi
result INFO installed "$(flatpak info "$app" | grep -E '^ *(Version|Installation|Runtime|Origin):' | tr -s ' ' | tr '\n' ';')"

# --- First start -------------------------------------------------------------
if ! desktop_file > /dev/null; then
  result FAIL desktop-entry 'The installed app has no desktop entry, so it is not in the app list.'
  exit 1
fi
tray_before=$(tray_items)
launch
if wait_for 90 service_up; then
  sleep 20
  if service_up && (( $(forager_processes) >= 2 )); then
    result PASS first-start "Started from its desktop entry; the window and the background service run ($(forager_processes) processes)."
  else
    result FAIL first-start 'Forager started and then exited.'
  fi
else
  result FAIL first-start 'The background service did not start within 90 seconds.'
fi
shot forager-first-start
python3 "$work/a11y.py" dump > a11y-forager.txt 2>&1
if grep -qi '^== .*forager' a11y-forager.txt; then
  result PASS window "The accessibility interface reads the Forager window ($(sed -n '/^== .*[Ff]orager/,/^== /p' a11y-forager.txt | wc -l) lines, in a11y-forager.txt)."
else
  result SKIP window 'The accessibility interface did not list a Forager window; see the screenshot.'
fi

# --- Tray icon ----------------------------------------------------------------
tray_after=$(tray_items)
if [[ -z $tray_host ]]; then
  result SKIP tray-icon 'No tray on this desktop. Forager runs without one; see first-start.'
elif [[ -n $tray_before ]] && (( $(tray_count "$tray_after") > $(tray_count "$tray_before") )); then
  result PASS tray-icon "A tray icon was registered when Forager started: $tray_after"
else
  result FAIL tray-icon "This desktop has a tray, but no icon was added when Forager started: before ${tray_before:-no answer}, after ${tray_after:-no answer}"
fi

# --- Reaching the host from inside the sandbox -------------------------------
# Forager runs hivectl on the host through flatpak-spawn --host.
host_name=$(grep '^NAME=' /etc/os-release)
seen_name=$(flatpak run --command=flatpak-spawn "$app" --host grep '^NAME=' /etc/os-release 2>&1)
if [[ $seen_name == "$host_name" ]]; then
  result PASS host-commands "A command started from inside the sandbox ran on the host ($host_name)."
else
  result FAIL host-commands "flatpak-spawn --host did not reach the host: $seen_name"
fi
result INFO host-container-runtime "From inside the sandbox: $(flatpak run --command=flatpak-spawn "$app" --host sh -c 'podman --version || docker --version' 2>&1 | tail -n 1)"
# shellcheck disable=SC2016 # Expand the directory inside the sandbox.
result INFO runtime-sockets "$(flatpak run --command=sh "$app" -c 'ls -d "$XDG_RUNTIME_DIR"/podman "$XDG_RUNTIME_DIR"/docker 2>&1' | tr '\n' ';')"

# --- A second start goes to the running Forager ------------------------------
before=$(forager_processes)
launch
sleep 15
after=$(forager_processes)
if (( after == before )); then
  result PASS second-start "Starting Forager again added no process ($after)."
else
  result FAIL second-start "Starting Forager again changed the processes from $before to $after."
fi

# --- Stop and start again ----------------------------------------------------
# flatpak kill, not the Quit Forager button: a person still checks that one.
flatpak kill "$app"
no_forager() { (( $(forager_processes) == 0 )); }
if wait_for 20 no_forager; then
  launch
  if wait_for 90 service_up; then
    sleep 15
    result PASS start-again 'After being stopped, Forager started again with its service.'
  else
    result FAIL start-again 'After being stopped, Forager did not start again.'
  fi
else
  result FAIL start-again 'Forager processes were left after flatpak kill.'
fi
shot forager-started-again
result INFO autostart "Entries in ~/.config/autostart: $(find "$HOME/.config/autostart" -type f -printf '%f ' 2>/dev/null)"
result INFO app-data "$(cd "$HOME/.var/app/$app" 2>/dev/null && find . -maxdepth 3 -type f | head -n 20 | tr '\n' ' ')"
flatpak kill "$app"

# --- Install from the Homebrew tap -------------------------------------------
# The supported way to install Forager (README.md), on a desktop that ships
# Homebrew. It installs the release the tap pins, not the bundle tested above.
brew=/home/linuxbrew/.linuxbrew/bin/brew
cask=hivecommons/hive/forager
from_tap() { flatpak info --user "$app" > /dev/null 2>&1; }
# Bluefin unpacks Homebrew in the background on the first start.
if [[ -e /usr/share/homebrew.tar.zst ]]; then wait_for 300 test -x "$brew"; fi
if [[ ! -x $brew ]]; then
  result SKIP homebrew-install 'This desktop does not ship Homebrew, so the install from the tap was not tried.'
else
  flatpak uninstall --noninteractive "$app"
  if installed; then
    result FAIL homebrew-install 'The Forager installed from the bundle could not be removed first.'
  elif "$brew" update && "$brew" install --cask "$cask" && from_tap; then
    result PASS homebrew-install "brew install --cask $cask worked: $("$brew" list --cask --versions forager)."
    launch
    if wait_for 90 service_up && sleep 15 && service_up && (( $(forager_processes) >= 2 )); then
      result PASS homebrew-start 'The Forager from the tap started from its desktop entry, with its service.'
    else
      result FAIL homebrew-start 'The Forager from the tap did not start, or did not stay up.'
    fi
    shot forager-from-the-tap
    flatpak kill "$app"
    if "$brew" uninstall --cask "$cask" && ! from_tap; then
      result PASS homebrew-uninstall 'brew uninstall removed Forager.'
    else
      result FAIL homebrew-uninstall 'Forager was still installed after brew uninstall.'
    fi
  else
    result FAIL homebrew-install "brew install --cask $cask failed; see guest.log."
  fi
fi
# run-vm.sh requires this line: the EXIT trap also reports a run cut short.
result INFO completed 'The check ran to its end.'
mark finished
