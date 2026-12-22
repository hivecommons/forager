#!/usr/bin/env bash
# Check that every host-reaching grant in the Flatpak manifest's finish-args
# (D-Bus names and filesystem paths) is documented in docs/permissions.md.
# Display sockets and network are standard GUI grants documented conceptually,
# so the check covers the grants that reach host services and files.
#   scripts/check-flatpak-permissions.sh [root]
#   scripts/check-flatpak-permissions.sh --self-test
# Exit status: 0 when every grant is documented, 1 when one is not,
# 2 on usage errors.
set -euo pipefail

manifest_rel=flatpak/io.github.hivecommons.Forager.yml
doc_rel=docs/permissions.md

# Print the finish-args grant lines of the manifest, one per line, without
# the leading list marker. The block ends at the next top-level key.
grants() {
  awk '
    /^finish-args:/ { in_args = 1; next }
    in_args && /^[^ \t]/ { in_args = 0 }
    in_args && /^[ \t]*- --/ { sub(/^[ \t]*- /, ""); print }
  ' "$1"
}

check() {
  local root=${1:-.}
  local manifest=$root/$manifest_rel doc=$root/$doc_rel
  if [[ ! -f $manifest || ! -f $doc ]]; then
    echo "Need $manifest_rel and $doc_rel under '$root'." >&2
    return 2
  fi
  local grant name status=0
  while IFS= read -r grant; do
    case $grant in
      --talk-name=* | --system-talk-name=*)
        name=${grant#*=}
        ;;
      --filesystem=*)
        name=${grant#*=}
        name=${name%%:*}
        ;;
      *)
        continue
        ;;
    esac
    if ! grep -qF -- "$name" "$doc"; then
      echo "$grant grants '$name', which $doc_rel does not document." >&2
      status=1
    fi
  done < <(grants "$manifest")
  return "$status"
}

self_test() (
  local work
  work=$(mktemp -d)
  trap 'rm -rf "$work"' EXIT
  mkdir -p "$work/flatpak" "$work/docs"
  write_manifest() {
    cat > "$work/$manifest_rel" <<'EOF'
app-id: io.github.hivecommons.Forager
runtime: org.gnome.Platform
finish-args:
  # Comments inside the block are not grants.
  - --talk-name=org.freedesktop.Flatpak
  - --talk-name=org.kde.StatusNotifierWatcher
  - --system-talk-name=org.example.Manager
  - --filesystem=xdg-run/podman:ro
  - --filesystem=~/.config/hive:ro
  - --socket=wayland
  - --share=network
cleanup:
  - /include
EOF
  }
  write_manifest
  cat > "$work/$doc_rel" <<'EOF'
# Forager Permissions

- Spawns hivectl on the host through the Flatpak portal (org.freedesktop.Flatpak)
- Talks to org.kde.StatusNotifierWatcher on the session bus
- Talks to the system manager org.example.Manager
- Detects the runtime through its socket (xdg-run/podman), read-only
- Reads profiles and relay state from ~/.config/hive
EOF
  check "$work" || { echo 'self-test: documented grants should pass' >&2; return 1; }
  # An undocumented session-bus name fails.
  sed -i '/^cleanup:/i\  - --talk-name=org.freedesktop.secrets' "$work/$manifest_rel"
  if check "$work" 2> /dev/null; then echo 'self-test: an undocumented talk-name should fail' >&2; return 1; fi
  # An undocumented system-bus name fails.
  write_manifest
  sed -i '/^cleanup:/i\  - --system-talk-name=org.freedesktop.systemd1' "$work/$manifest_rel"
  if check "$work" 2> /dev/null; then echo 'self-test: an undocumented system-talk-name should fail' >&2; return 1; fi
  # An undocumented filesystem path fails, with :ro stripped before the lookup.
  write_manifest
  sed -i '/^cleanup:/i\  - --filesystem=xdg-run/docker:ro' "$work/$manifest_rel"
  if check "$work" 2> /dev/null; then echo 'self-test: an undocumented filesystem path should fail' >&2; return 1; fi
  # Grants after the finish-args block are not checked.
  write_manifest
  sed -i 's/^  - \/include/  - --talk-name=org.not.granted/' "$work/$manifest_rel"
  check "$work" || { echo 'self-test: grants outside finish-args should be ignored' >&2; return 1; }
  # A grant of the whole host filesystem fails. It has no ':ro' suffix, so it
  # is read-write, and the word "host" in the document's prose does not excuse it.
  write_manifest
  sed -i '/^cleanup:/i\  - --filesystem=host' "$work/$manifest_rel"
  if check "$work" 2> /dev/null; then echo 'self-test: --filesystem=host should fail' >&2; return 1; fi
  # A path is documented only as a whole word: xdg-run/podman in the
  # document does not document all of xdg-run.
  write_manifest
  sed -i '/^cleanup:/i\  - --filesystem=xdg-run:ro' "$work/$manifest_rel"
  if check "$work" 2> /dev/null; then echo 'self-test: --filesystem=xdg-run:ro should fail when only xdg-run/podman is documented' >&2; return 1; fi
  # A documented read-only path fails once it is no longer read-only, and
  # the message says so.
  local suffix out
  for suffix in '' :rw :create; do
    write_manifest
    sed -i "s|~/.config/hive:ro|~/.config/hive$suffix|" "$work/$manifest_rel"
    if out=$(check "$work" 2>&1); then echo "self-test: --filesystem=~/.config/hive$suffix should fail" >&2; return 1; fi
    if [[ $out != *'not read-only'* ]]; then echo "self-test: --filesystem=~/.config/hive$suffix should be reported as not read-only" >&2; return 1; fi
  done
  # Any other finish-arg fails unless it is one of the display, network and
  # GPU grants, and the message names it.
  local extra
  for extra in --socket=session-bus --socket=system-bus --device=all --persist=.config; do
    write_manifest
    sed -i "/^cleanup:/i\\  - $extra" "$work/$manifest_rel"
    if out=$(check "$work" 2>&1); then echo "self-test: $extra should fail" >&2; return 1; fi
    if [[ $out != *"$extra"* ]]; then echo "self-test: the message for $extra should name it" >&2; return 1; fi
  done
  # A bus name the app owns is documented like one it talks to.
  write_manifest
  sed -i '/^cleanup:/i\  - --own-name=org.example.Owned' "$work/$manifest_rel"
  if out=$(check "$work" 2>&1); then echo 'self-test: an undocumented --own-name should fail' >&2; return 1; fi
  if [[ $out != *'--own-name=org.example.Owned'* ]]; then echo 'self-test: the message for --own-name should name it' >&2; return 1; fi
  echo '- Owns its own bus name (org.example.Owned)' >> "$work/$doc_rel"
  check "$work" || { echo 'self-test: a documented --own-name should pass' >&2; return 1; }
  # The display, network and GPU grants pass without being documented.
  write_manifest
  for extra in --share=ipc --socket=fallback-x11 --socket=x11 --device=dri; do
    sed -i "/^cleanup:/i\\  - $extra" "$work/$manifest_rel"
  done
  check "$work" || { echo 'self-test: the display, network and GPU grants should pass' >&2; return 1; }
  # A quoted item, and one with more than one space after the dash, is read
  # like any other.
  local item
  for item in '- "--talk-name=org.freedesktop.secrets"' "- '--filesystem=/etc:ro'" '-   --talk-name=org.freedesktop.secrets'; do
    write_manifest
    sed -i "/^cleanup:/i\\  $item" "$work/$manifest_rel"
    if check "$work" 2> /dev/null; then echo "self-test: the undocumented item [$item] should fail" >&2; return 1; fi
  done
  # Quoted grants that are documented still pass.
  write_manifest
  sed -i 's|^  - --talk-name=org.kde.StatusNotifierWatcher$|  - "--talk-name=org.kde.StatusNotifierWatcher"|' "$work/$manifest_rel"
  sed -i "s|^  - --filesystem=xdg-run/podman:ro\$|  - '--filesystem=xdg-run/podman:ro'|" "$work/$manifest_rel"
  check "$work" || { echo 'self-test: quoted documented grants should pass' >&2; return 1; }
  # A grant that is not read-only passes once the document names it with its
  # access suffix.
  write_manifest
  sed -i 's|~/.config/hive:ro|~/.config/hive:create|' "$work/$manifest_rel"
  echo '- Creates its profile directory when it is missing (~/.config/hive:create)' >> "$work/$doc_rel"
  check "$work" || { echo 'self-test: a documented :create grant should pass' >&2; return 1; }
  echo 'check-flatpak-permissions self-test passed.'
)

case ${1:-} in
  --self-test) [[ $# -eq 1 ]] || exit 2; self_test ;;
  '') check ;;
  -*) echo "Usage: $0 [root] | --self-test" >&2; exit 2 ;;
  *) [[ $# -le 1 ]] || exit 2; check "$@" ;;
esac
