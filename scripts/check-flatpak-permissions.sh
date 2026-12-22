#!/usr/bin/env bash
# Check that every host-reaching grant in the Flatpak manifest's finish-args
# (D-Bus names and filesystem paths) is documented in docs/permissions.md,
# and that a filesystem grant the manifest limits to read-only (:ro) is not
# documented with a "Write:" detail line claiming write access to it.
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

# Print the paths of filesystem grants the manifest limits to read-only,
# with the ':ro' access flag stripped.
ro_filesystem_paths() {
  local grant name
  while IFS= read -r grant; do
    case $grant in
      --filesystem=*)
        name=${grant#--filesystem=}
        case $name in
          *:ro) printf '%s\n' "${name%:ro}" ;;
        esac
        ;;
    esac
  done < <(grants "$1")
}

# Print the "Write:" detail lines of every doc section that documents the
# given path. Sections are the blocks between '---' separator lines, and a
# "Write:" detail line is the doc's way of claiming write access, so any
# such line in a section about a read-only grant is a mismatch.
write_claims() {
  awk -v path="$1" '
    function flush() {
      if (mentions && claims != "") printf "%s", claims
      mentions = 0
      claims = ""
    }
    /^---[ \t]*$/ { flush(); next }
    {
      if (index($0, path) > 0) mentions = 1
      if ($0 ~ /^[ \t]*-[ \t]*Write:/) claims = claims $0 "\n"
    }
    END { flush() }
  ' "$2"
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
  local ro_path claim
  while IFS= read -r ro_path; do
    while IFS= read -r claim; do
      echo "$doc_rel claims write access to '$ro_path', which the manifest grants read-only:" >&2
      echo "  $claim" >&2
      status=1
    done < <(write_claims "$ro_path" "$doc")
  done < <(ro_filesystem_paths "$manifest")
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
  write_doc() {
    cat > "$work/$doc_rel" <<'EOF'
# Forager Permissions

- Spawns hivectl on the host through the Flatpak portal (org.freedesktop.Flatpak)
- Talks to org.kde.StatusNotifierWatcher on the session bus
- Talks to the system manager org.example.Manager
- Detects the runtime through its socket (xdg-run/podman), read-only
- Reads profiles and relay state from ~/.config/hive
EOF
  }
  write_manifest
  write_doc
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
  # A "Write:" detail for a path the manifest grants read-only fails.
  write_manifest
  write_doc
  cat >> "$work/$doc_rel" <<'EOF'

---

## hive configuration directory (~/.config/hive)

**Details:**
- Read: profiles and relay state
- Write: new profiles when joining a hive
EOF
  if check "$work" 2> /dev/null; then echo 'self-test: a write claim for a read-only grant should fail' >&2; return 1; fi
  # Writes attributed to a host-side helper are not claims of write access.
  write_manifest
  write_doc
  cat >> "$work/$doc_rel" <<'EOF'

---

## hive configuration directory (~/.config/hive)

**Details:**
- Read: profiles and relay state
- New profiles are written by hivectl on the host, not through this grant
EOF
  check "$work" || { echo 'self-test: host-side writes should pass' >&2; return 1; }
  echo 'check-flatpak-permissions self-test passed.'
)

case ${1:-} in
  --self-test) [[ $# -eq 1 ]] || exit 2; self_test ;;
  '') check ;;
  -*) echo "Usage: $0 [root] | --self-test" >&2; exit 2 ;;
  *) [[ $# -le 1 ]] || exit 2; check "$@" ;;
esac
