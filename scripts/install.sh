#!/usr/bin/env bash
# Install, update or remove Forager for the person who runs this. No root.
#   install.sh                       install or update the latest release
#   install.sh --uninstall           remove Forager, and its settings
#   install.sh --uninstall --keep-settings
#   install.sh --self-test
# FORAGER_RELEASE_URL overrides the folder the program and its checksum are
# fetched from (tests use a file:// folder). FORAGER_ARCH overrides uname -m.
# Exit status: 0 when the install, update, removal or self-test succeeds,
# 1 when it fails (Forager still runs, the download or checksum failed), 2 on
# usage errors.
set -euo pipefail

repo=hivecommons/forager
base=${FORAGER_RELEASE_URL:-https://github.com/$repo/releases/latest/download}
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
  local run=(env -i PATH="$PATH" HOME="$t/home" FORAGER_RELEASE_URL="file://$t/rel" bash "$0")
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
