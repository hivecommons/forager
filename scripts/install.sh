#!/usr/bin/env bash
# Install, update or remove Forager for the person who runs this. No root.
#   install.sh                       install or update the latest release
#   install.sh --uninstall           remove Forager, and its settings
#   install.sh --uninstall --keep-settings
#   install.sh --self-test
# FORAGER_RELEASE_URL overrides the folder the program and its checksum are
# fetched from (tests use a file:// folder). FORAGER_ARCH overrides uname -m.
# FORAGER_LATEST_URL and FORAGER_KNOWN_BAD_URL override where the latest
# release's tag and the withdrawn-release list are read from (tests use
# file:// files).
# Exit status: 0 when the install, update, removal or self-test succeeds,
# 1 when it fails (Forager still runs, the download or checksum failed,
# the latest release was withdrawn), 2 on usage errors.
set -euo pipefail

repo=hivecommons/forager
base=${FORAGER_RELEASE_URL:-https://github.com/$repo/releases/latest/download}
known_bad_url=${FORAGER_KNOWN_BAD_URL:-https://raw.githubusercontent.com/$repo/main/known-bad-releases.json}
latest_url=${FORAGER_LATEST_URL:-https://api.github.com/repos/$repo/releases/latest}
bin_dir=${XDG_BIN_HOME:-$HOME/.local/bin}
data_dir=${XDG_DATA_HOME:-$HOME/.local/share}
config_dir=${XDG_CONFIG_HOME:-$HOME/.config}
state_dir=${XDG_STATE_HOME:-$HOME/.local/state}
program=$bin_dir/forager-web
desktop_file=$data_dir/applications/io.github.hivecommons.Forager.desktop
autostart_file=$config_dir/autostart/io.github.hivecommons.Forager.desktop

die() { echo "forager install: $*" >&2; exit 1; }

arch_name() {
  case ${FORAGER_ARCH:-$(uname -m)} in
    x86_64 | amd64) echo x86_64 ;;
    aarch64 | arm64) echo aarch64 ;;
    *) die "there is no Forager for ${FORAGER_ARCH:-$(uname -m)}; x86_64 and aarch64 only." ;;
  esac
}

# Forager's background service outlives its tab. Replacing or removing the
# program under it would leave an old service running, so ask for a quit,
# which hands back or finishes the task first.
refuse_while_running() {
  if pgrep -u "$(id -u)" -f 'forager-web --service' >/dev/null 2>&1; then
    die "Forager is running. Choose Quit Forager in its page, then run this again."
  fi
}

# The core of a version: the part before a '-' or '+' suffix, so a test tag
# such as v0.2.0-test.1 is the same release as the final v0.2.0, as the
# program's own version comparison treats it.
version_core() { local v=${1#v}; echo "${v%%[-+]*}"; }

# The maintainers' list of releases that were withdrawn because of a fault,
# the same list the program's own update check reads. The latest release is
# not installed when the list names it. A list that cannot be fetched, or
# that this script cannot read, is ignored rather than guessed at, so a
# withdrawal is never claimed on a technicality.
refuse_withdrawn_release() {
  local list tag entry version install
  # Both reads are silent on purpose, like the program's own update check:
  # a list that cannot be read is skipped without saying so, and the
  # install goes ahead.
  list=$(curl --fail --silent --location --proto '=https,file' \
    "$known_bad_url") || return 0
  # Whitespace is dropped so the entries can be read whatever layout the
  # file uses.
  list=$(tr -d ' \t\n' <<<"$list")
  [[ $(sed -n 's/.*"schema":\([0-9][0-9]*\).*/\1/p' <<<"$list") == 1 ]] || return 0
  tag=$(curl --fail --silent --location --proto '=https,file' \
    -H 'accept: application/vnd.github+json' -H 'user-agent: forager' \
    "$latest_url" | sed -n 's/.*"tag_name":"\([^"]*\)".*/\1/p' | head -n1) ||
    return 0
  [[ -n $tag ]] || return 0
  while IFS= read -r entry; do
    version=$(sed -n 's/.*"version":"\([^"]*\)".*/\1/p' <<<"$entry")
    install=$(sed -n 's/.*"install":"\([^"]*\)".*/\1/p' <<<"$entry")
    if [[ -n $install && $(version_core "$version") == "$(version_core "$tag")" ]]; then
      die "Forager release v${tag#v} was withdrawn by the maintainers. Install v${install#v} instead: https://github.com/$repo/releases/tag/v${install#v}"
    fi
  done < <(grep -o '{[^{}]*}' <<<"$list")
}

write_desktop_entry() {
  mkdir -p "$(dirname "$desktop_file")"
  cat >"$desktop_file" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Forager
GenericName=Hive Contributor
Comment=Contribute to AI-assisted development hives
Exec=$program %u
Icon=io.github.hivecommons.Forager
Terminal=false
Categories=Development;
MimeType=x-scheme-handler/forager;
Keywords=hive;ai;contributor;relay;claude;
DESKTOP
  chmod 644 "$desktop_file"
  if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$(dirname "$desktop_file")" >/dev/null 2>&1 || true
  fi
  if command -v xdg-mime >/dev/null 2>&1; then
    xdg-mime default "$(basename "$desktop_file")" x-scheme-handler/forager >/dev/null 2>&1 || true
  fi
}

install_forager() {
  local arch file work
  arch=$(arch_name)
  file=forager-web-$arch
  refuse_while_running
  refuse_withdrawn_release
  work=$(mktemp -d)
  # shellcheck disable=SC2064  # expanded now on purpose: the variable is local
  trap "rm -rf '$work'" EXIT
  curl --fail --silent --show-error --location --proto '=https,file' \
    --output "$work/$file" "$base/$file" || die "could not download $file."
  curl --fail --silent --show-error --location --proto '=https,file' \
    --output "$work/$file.sha256" "$base/$file.sha256" || die "could not download $file.sha256."
  (cd "$work" && sha256sum --check --status "$file.sha256") ||
    die "the checksum of $file does not match. Nothing was installed."
  mkdir -p "$bin_dir"
  install -m 755 "$work/$file" "$program.new"
  mv -f "$program.new" "$program"
  write_desktop_entry
  echo "Forager is installed in $program."
  case ":$PATH:" in *":$bin_dir:"*) ;; *) echo "Add $bin_dir to your PATH to start it from a terminal." ;; esac
  if [[ -z ${DISPLAY:-}${WAYLAND_DISPLAY:-} ]]; then
    echo "This computer has no desktop. Run 'forager-web' and open the address it prints."
  fi
}

uninstall_forager() {
  local keep=$1
  refuse_while_running
  rm -f "$program" "$program.new" "$desktop_file" "$autostart_file"
  if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$(dirname "$desktop_file")" >/dev/null 2>&1 || true
  fi
  if [[ $keep != keep ]]; then
    rm -rf "$config_dir/forager" "$data_dir/forager" "$state_dir/forager"
  fi
  echo "Forager is removed."
  if [[ $keep == keep ]]; then echo "Your settings are kept."; fi
}

self_test() {
  local t arch fail=0 out status
  t=$(mktemp -d)
  # shellcheck disable=SC2064  # expanded now on purpose: the variable is local
  trap "rm -rf '$t'" EXIT
  arch=$(arch_name)
  mkdir -p "$t/rel" "$t/home"
  printf '#!/bin/sh\necho forager\n' >"$t/rel/forager-web-$arch"
  (cd "$t/rel" && sha256sum "forager-web-$arch" >"forager-web-$arch.sha256")
  # The withdrawn-release list the install checks: empty at first, filled in
  # for the refusal below. The latest release answers v0.1.0.
  printf '%s\n' '{"schema":1,"known_bad":[]}' >"$t/known-bad.json"
  printf '%s\n' '{"tag_name":"v0.1.0"}' >"$t/latest.json"
  local run=(env -i PATH="$PATH" HOME="$t/home" FORAGER_RELEASE_URL="file://$t/rel" \
    FORAGER_KNOWN_BAD_URL="file://$t/known-bad.json" \
    FORAGER_LATEST_URL="file://$t/latest.json" bash "$0")
  check() { if ! "$@"; then echo "FAIL: $*" >&2; fail=1; fi; }
  local desk=$t/home/.local/share/applications/io.github.hivecommons.Forager.desktop

  "${run[@]}" >/dev/null || fail=1
  check test -x "$t/home/.local/bin/forager-web"
  check grep -q 'x-scheme-handler/forager' "$desk"
  check grep -q "Exec=$t/home/.local/bin/forager-web %u" "$desk"

  # Running again updates; settings stay.
  mkdir -p "$t/home/.config/forager" && echo keep >"$t/home/.config/forager/settings.json"
  "${run[@]}" >/dev/null || fail=1
  check test -f "$t/home/.config/forager/settings.json"

  # A bad checksum installs nothing and leaves the old program in place.
  echo tampered >>"$t/rel/forager-web-$arch"
  status=0; out=$("${run[@]}" 2>&1) || status=$?
  if [[ $status == 0 ]]; then echo "FAIL: bad checksum accepted" >&2; fail=1; fi
  check test "$status" -eq 1
  check grep -q 'checksum' <<<"$out"
  check grep -q forager "$t/home/.local/bin/forager-web"
  check test "$(grep -c tampered "$t/home/.local/bin/forager-web")" = 0

  # A release the maintainers withdrew is not installed: the list names the
  # latest release, the run fails saying what to install instead, and the
  # old program stays in place.
  (cd "$t/rel" && sha256sum "forager-web-$arch" >"forager-web-$arch.sha256")
  printf '%s\n' '{"schema":1,"known_bad":[{"version":"0.1.0","install":"0.0.9"}]}' >"$t/known-bad.json"
  status=0; out=$("${run[@]}" 2>&1) || status=$?
  check test "$status" -eq 1
  check grep -q 'withdrawn' <<<"$out"
  check grep -q '0.0.9' <<<"$out"
  check test -x "$t/home/.local/bin/forager-web"

  # A list this script cannot read does not block the install: an unknown
  # schema is ignored rather than guessed at.
  printf '%s\n' '{"schema":2,"known_bad":[{"version":"0.1.0","install":"0.0.9"}]}' >"$t/known-bad.json"
  "${run[@]}" >/dev/null || fail=1
  check test -x "$t/home/.local/bin/forager-web"

  # A list that cannot be fetched does not block the install either.
  env -i PATH="$PATH" HOME="$t/home" FORAGER_RELEASE_URL="file://$t/rel" \
    FORAGER_LATEST_URL="file://$t/latest.json" \
    FORAGER_KNOWN_BAD_URL="file://$t/no-such-list.json" \
    bash "$0" >/dev/null || fail=1
  check test -x "$t/home/.local/bin/forager-web"

  # Removing keeps settings on request, and takes them otherwise.
  mkdir -p "$t/home/.config/autostart"
  : >"$t/home/.config/autostart/io.github.hivecommons.Forager.desktop"
  "${run[@]}" --uninstall --keep-settings >/dev/null || fail=1
  check test ! -e "$t/home/.local/bin/forager-web"
  check test ! -e "$desk"
  check test ! -e "$t/home/.config/autostart/io.github.hivecommons.Forager.desktop"
  check test -f "$t/home/.config/forager/settings.json"
  "${run[@]}" --uninstall >/dev/null || fail=1
  check test ! -e "$t/home/.config/forager"

  # An unknown architecture is refused.
  if FORAGER_ARCH=riscv64 bash "$0" >/dev/null 2>&1; then echo "FAIL: riscv64 accepted" >&2; fail=1; fi

  # A usage error is told apart from a failed run: it exits 2.
  status=0; bash "$0" --no-such-option >/dev/null 2>&1 || status=$?
  check test "$status" -eq 2
  status=0; bash "$0" --uninstall --no-such-option >/dev/null 2>&1 || status=$?
  check test "$status" -eq 2
  if [[ $fail == 0 ]]; then echo "install.sh self-test passed"; fi
  return "$fail"
}

usage() { echo "Usage: $0 [--uninstall [--keep-settings]] | --self-test" >&2; }

case ${1:-} in
  --self-test) [[ $# -eq 1 ]] || { usage; exit 2; }; self_test ;;
  --uninstall)
    case ${2:-} in
      '') [[ $# -eq 1 ]] || { usage; exit 2; }; uninstall_forager remove ;;
      --keep-settings) [[ $# -eq 2 ]] || { usage; exit 2; }; uninstall_forager keep ;;
      *) usage; exit 2 ;;
    esac ;;
  '') install_forager ;;
  *) usage; exit 2 ;;
esac
