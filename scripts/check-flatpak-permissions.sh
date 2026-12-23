#!/usr/bin/env bash
# Check the Flatpak manifest's finish-args against docs/permissions.md, and
# the autostart commandline against the manifest's `command:`.
# - A D-Bus name (--talk-name, --system-talk-name, --own-name,
#   --system-own-name) and a read-only filesystem path
#   (--filesystem=PATH:ro) must be written in the document as a whole word.
# - A filesystem grant that is not read-only must be written in the document
#   with its access suffix (PATH:rw, PATH:create). One with no suffix is
#   read-write and always fails.
# - A section of the document that documents a read-only filesystem path
#   must not carry a "Write:" detail line: that line is the document's way
#   of claiming write access, which a read-only grant contradicts.
# - The display, network and GPU grants reach no host service or file and
#   need no entry. Any other finish-arg fails.
# - The commandline src-tauri/src/autostart.rs hands the Background portal
#   must be [COMMAND, --service], where COMMAND is the manifest's
#   `command:`. Inside the Flatpak the portal writes the login entry on the
#   host itself and builds its Exec from that commandline (flatpak run
#   --command=COMMAND APP_ID --service), so a first word that is not the
#   manifest's command, or an absolute path from inside the sandbox, leaves
#   an entry that cannot start the app.
#   scripts/check-flatpak-permissions.sh [root]
#   scripts/check-flatpak-permissions.sh --self-test
# Exit status: 0 when every grant is documented or allowed, 1 when one is
# not, 2 on usage errors.
set -euo pipefail

manifest_rel=flatpak/io.github.hivecommons.Forager.yml
doc_rel=docs/permissions.md
autostart_rel=src-tauri/src/autostart.rs

# Print the items of the manifest's finish-args list, one per line, without
# the leading list marker and without the quotes around a quoted item. The
# block ends at the next top-level key.
grants() {
  awk -v sq="'" '
    /^finish-args:/ { in_args = 1; next }
    in_args && /^[^ \t]/ { in_args = 0 }
    in_args && /^[ \t]*-[ \t]/ {
      sub(/^[ \t]*-[ \t]+/, "")
      sub(/[ \t]+$/, "")
      first = substr($0, 1, 1)
      if ((first == "\"" || first == sq) && length($0) > 1 && substr($0, length($0), 1) == first)
        $0 = substr($0, 2, length($0) - 2)
      print
    }
  ' "$1"
}

# Succeed when the file $2 contains the text $1 as a whole word: the
# character before it and the character after it are not a letter, a digit
# or one of . / ~ _ -
documents() {
  [[ -n $1 ]] || return 1
  want=$1 awk '
    BEGIN { want = ENVIRON["want"]; part = "[A-Za-z0-9./~_-]" }
    {
      rest = $0
      base = 0
      while ((at = index(rest, want)) > 0) {
        start = base + at
        before = start > 1 ? substr($0, start - 1, 1) : ""
        after = substr($0, start + length(want), 1)
        if (before !~ part && after !~ part) { found = 1; exit }
        rest = substr(rest, at + 1)
        base = start
      }
    }
    END { exit !found }
  ' "$2"
}

# Print the paths of filesystem grants the manifest limits to read-only,
# with the ':ro' suffix stripped.
ro_filesystem_paths() {
  local grant name
  while IFS= read -r grant; do
    case $grant in
      --filesystem=*:ro)
        name=${grant#--filesystem=}
        printf '%s\n' "${name%:ro}"
        ;;
    esac
  done < <(grants "$1")
}

# Print the "Write:" detail lines of every section of the file $2 that
# documents the path $1. Sections are the blocks between '---' separator
# lines, a "Write:" detail line is the document's way of claiming write
# access, and the path counts as documented only as a whole word, like in
# documents() above.
write_claims() {
  want=$1 awk '
    function flush() {
      if (mentions && claims != "") printf "%s", claims
      mentions = 0
      claims = ""
    }
    BEGIN { want = ENVIRON["want"]; part = "[A-Za-z0-9./~_-]" }
    /^---[ \t]*$/ { flush(); next }
    {
      if (!mentions) {
        rest = $0
        base = 0
        while ((at = index(rest, want)) > 0) {
          start = base + at
          before = start > 1 ? substr($0, start - 1, 1) : ""
          after = substr($0, start + length(want), 1)
          if (before !~ part && after !~ part) { mentions = 1; break }
          rest = substr(rest, at + 1)
          base = start
        }
      }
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
      --talk-name=* | --system-talk-name=* | --own-name=* | --system-own-name=*)
        name=${grant#*=}
        ;;
      --filesystem=*:ro)
        name=${grant#*=}
        name=${name%:ro}
        ;;
      --filesystem=*:*)
        name=${grant#*=}
        if ! documents "$name" "$doc"; then
          echo "$grant is not read-only, and $doc_rel does not document '$name'." >&2
          status=1
        fi
        continue
        ;;
      --filesystem=*)
        echo "$grant is not read-only: with no ':ro' suffix it is read-write. Add ':ro', or add ':rw' and document the path with that suffix in $doc_rel." >&2
        status=1
        continue
        ;;
      --share=network | --share=ipc | --socket=wayland | --socket=fallback-x11 | --socket=x11 | --device=dri)
        # Display, network and GPU: these reach no host service or file.
        continue
        ;;
      *)
        echo "$grant is not allowed: this check only accepts documented D-Bus names and filesystem paths, and the display, network and GPU grants." >&2
        status=1
        continue
        ;;
    esac
    if ! documents "$name" "$doc"; then
      echo "$grant grants '$name', which $doc_rel does not document." >&2
      status=1
    fi
  done < <(grants "$manifest")

  # A "Write:" detail line in a section that documents a read-only
  # filesystem path claims write access the grant does not give.
  local ro_path claim
  while IFS= read -r ro_path; do
    [[ -n $ro_path ]] || continue
    while IFS= read -r claim; do
      echo "$doc_rel claims write access to '$ro_path', which the manifest grants read-only:" >&2
      echo "  $claim" >&2
      status=1
    done < <(write_claims "$ro_path" "$doc")
  done < <(ro_filesystem_paths "$manifest")

  # The manifest's `command:` is what `flatpak run --command=` starts, so
  # it must be the first word of the autostart commandline; the tree may
  # hold no Rust source (a self-test fixture), in which case there is
  # nothing to compare it with.
  local autostart=$root/$autostart_rel app_command
  app_command=$(awk '$1 == "command:" { print $2; exit }' "$manifest")
  if [[ -n $app_command && -f $autostart ]] &&
     ! grep -qF "[\"$app_command\", \"--service\"]" "$autostart"; then
    echo "$autostart_rel must hand the Background portal [\"$app_command\", \"--service\"] as its autostart command, or the login entry the portal writes on the host cannot start the app." >&2
    status=1
  fi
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
command: forager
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
  # The autostart commandline names the manifest's command and --service.
  # The cases above ran with no Rust source in the fixture, which the check
  # skips; with one, a matching commandline passes.
  mkdir -p "$work/src-tauri/src"
  printf '%s\n' 'const AUTOSTART_COMMAND: [&str; 2] = ["forager", "--service"];' \
    > "$work/$autostart_rel"
  write_manifest
  check "$work" || { echo 'self-test: the autostart command naming the manifest command should pass' >&2; return 1; }
  # A commandline naming another command fails, and the message names the
  # command it should have named.
  printf '%s\n' 'const AUTOSTART_COMMAND: [&str; 2] = ["forager-gui", "--service"];' \
    > "$work/$autostart_rel"
  if out=$(check "$work" 2>&1); then echo 'self-test: an autostart command the manifest does not name should fail' >&2; return 1; fi
  if [[ $out != *'["forager", "--service"]'* ]]; then echo 'self-test: the message for a wrong autostart command should name the command it expects' >&2; return 1; fi
  # A manifest that renames its command fails against the same source.
  printf '%s\n' 'const AUTOSTART_COMMAND: [&str; 2] = ["forager", "--service"];' \
    > "$work/$autostart_rel"
  write_manifest
  sed -i 's/^command: forager$/command: hiveforager/' "$work/$manifest_rel"
  if check "$work" 2> /dev/null; then echo 'self-test: a renamed manifest command should fail the autostart check' >&2; return 1; fi
  # A "Write:" detail line in a section that documents a read-only
  # filesystem path fails, and the message names the path.
  write_manifest
  write_doc
  cat >> "$work/$doc_rel" <<'EOF'

---

## hive configuration directory (~/.config/hive)

**Details:**
- Read: profiles and relay state
- Write: new profiles when joining a hive
EOF
  if out=$(check "$work" 2>&1); then echo 'self-test: a write claim for a read-only grant should fail' >&2; return 1; fi
  if [[ $out != *"claims write access to '~/.config/hive'"* ]]; then echo 'self-test: the write-claim message should name the path' >&2; return 1; fi
  # Writes a host-side helper makes are not claims of the app's write access.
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
  # A "Write:" detail line in a section about another path does not fail:
  # claims do not leak across sections.
  write_manifest
  write_doc
  cat >> "$work/$doc_rel" <<'EOF'

---

## tray icon folder (xdg-run/tray-icon)

**Details:**
- Write: the icon image
EOF
  check "$work" || { echo 'self-test: a write claim for another path should pass' >&2; return 1; }
  # A "Write:" detail line for a path the manifest grants write access to
  # does not fail: only read-only paths are checked for write claims.
  write_manifest
  write_doc
  cat >> "$work/$doc_rel" <<'EOF'

---

## hive configuration directory (~/.config/hive:create)

**Details:**
- Read: profiles and relay state
- Write: new profiles when joining a hive
EOF
  sed -i 's|~/.config/hive:ro|~/.config/hive:create|' "$work/$manifest_rel"
  check "$work" || { echo 'self-test: a write claim for a writable grant should pass' >&2; return 1; }
  echo 'check-flatpak-permissions self-test passed.'
)

case ${1:-} in
  --self-test) [[ $# -eq 1 ]] || exit 2; self_test ;;
  '') check ;;
  -*) echo "Usage: $0 [root] | --self-test" >&2; exit 2 ;;
  *) [[ $# -le 1 ]] || exit 2; check "$@" ;;
esac
