#!/usr/bin/env bash
# Install, update or remove Forager for the person who runs this. No root.
#   install.sh                       install or update the latest release
#   install.sh --uninstall           remove Forager, and its settings
#   install.sh --uninstall --keep-settings
#   install.sh --self-test
#   install.sh --self-test-signature   (downloads cosign; run in a checkout)
# FORAGER_RELEASE_URL overrides the folder the program, its checksum and its
# signature are fetched from (tests use a file:// folder). FORAGER_COSIGN_URL
# does the same for cosign, whose checksum is pinned below. FORAGER_ARCH
# overrides uname -m.
# FORAGER_LATEST_URL and FORAGER_KNOWN_BAD_URL override where the latest
# release's tag and the withdrawn-release list are read from (tests use
# file:// files).
# Exit status: 0 when the install, update, removal or self-test succeeds,
# 1 when it fails (Forager still runs, the download, checksum or
# signature failed, the latest release was withdrawn), 2 on usage errors.
set -euo pipefail

repo=hivecommons/forager
base=${FORAGER_RELEASE_URL:-https://github.com/$repo/releases/latest/download}
known_bad_url=${FORAGER_KNOWN_BAD_URL:-https://raw.githubusercontent.com/$repo/main/known-bad-releases.json}
latest_url=${FORAGER_LATEST_URL:-https://api.github.com/repos/$repo/releases/latest}
# Who must have signed the program: this repository's release workflow, run for
# a version tag, with a certificate issued for a GitHub Actions run.
signer='^https://github\.com/hivecommons/forager/\.github/workflows/release\.yml@refs/tags/v'
issuer=https://token.actions.githubusercontent.com
# The cosign that checks the signature on a computer without cosign 3. To move
# to another version, change all three, from its cosign_checksums.txt.
cosign_version=v3.1.7
cosign_sha256_x86_64=51c91de4d1a42872db0067b48518175e8cb08f6c1d53c21bdc8cb1c552f53afe
cosign_sha256_aarch64=c84ae4e7cf6e53144927a255cc74f160d737d916332d2e78eec681ec33b90977
cosign_url=${FORAGER_COSIGN_URL:-https://github.com/sigstore/cosign/releases/download/$cosign_version}
bin_dir=${XDG_BIN_HOME:-$HOME/.local/bin}
data_dir=${XDG_DATA_HOME:-$HOME/.local/share}
config_dir=${XDG_CONFIG_HOME:-$HOME/.config}
state_dir=${XDG_STATE_HOME:-$HOME/.local/state}
program=$bin_dir/forager-web
desktop_file=$data_dir/applications/io.github.hivecommons.Forager.desktop
autostart_file=$config_dir/autostart/io.github.hivecommons.Forager.desktop
icon_file=$data_dir/icons/hicolor/scalable/apps/io.github.hivecommons.Forager.svg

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

fetch() {
  curl --fail --silent --show-error --location --proto '=https,file' \
    --output "$1" "$2/$(basename "$1")" || die "could not download $(basename "$1")."
}

# Download the pinned cosign for architecture $2 into folder $1. It is made
# executable only when it is the file whose checksum this script carries.
fetch_cosign() {
  local file sum
  case $2 in
    x86_64) file=cosign-linux-amd64 sum=$cosign_sha256_x86_64 ;;
    aarch64) file=cosign-linux-arm64 sum=$cosign_sha256_aarch64 ;;
  esac
  fetch "$1/$file" "$cosign_url"
  sha256sum --check --status <<<"$sum  $1/$file" ||
    die "the checksum of $file, which checks Forager's signature, does not match. Nothing was installed."
  chmod 700 "$1/$file"
  cosign=$1/$file
}

# Set $cosign to the person's own cosign when it is version 3 or later, which
# reads the release's bundles, and otherwise to the pinned one, kept in $1.
find_cosign() {
  local major
  major=$(cosign version --json 2>/dev/null |
    sed -n 's/.*"gitVersion": *"v\([0-9][0-9]*\)\..*/\1/p') || major=
  if [[ -n $major && $major -ge 3 ]]; then
    cosign=cosign
  else
    echo "Downloading cosign (about 140 MB, not kept) to check Forager's signature."
    fetch_cosign "$1" "$(arch_name)"
  fi
}

# Whether file $2 is signed by $signer, as its bundle $3 says. $1 is a folder
# for cosign's own files, so that nothing is left in the home folder.
signature_holds() {
  TUF_ROOT=$1/sigstore "$cosign" verify-blob --bundle "$3" \
    --certificate-identity-regexp "$signer" \
    --certificate-oidc-issuer "$issuer" "$2"
}

# The icon is carried in this script, so it needs no download and nothing
# unchecked is fetched. It is the same drawing as ui/icon.svg. A
# failure here never fails the install: the entry then shows a generic icon.
write_icon() {
  {
    mkdir -p "$(dirname "$icon_file")" &&
      cat >"$icon_file.new" <<'FORAGER_ICON_EOF' &&
<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64" viewBox="0 0 64 64">
  <path d="M32 3 L57.5 17.5 V46.5 L32 61 L6.5 46.5 V17.5 Z" fill="#f59e0b" stroke="#f59e0b" stroke-width="3" stroke-linejoin="round"/><g transform="translate(31 35) scale(0.86) rotate(-8)"><path d="M-25 12 L-19 5 L-17 13 Z" fill="#14284b" stroke="#14284b" stroke-width="2" stroke-linejoin="round"/>
  <ellipse cx="-13" cy="-15" rx="7.5" ry="12.5" transform="rotate(-32 -13 -15)" fill="#cfe8fb" stroke="#14284b" stroke-width="2.6"/>
  <ellipse cx="-1" cy="-18" rx="7" ry="12" transform="rotate(4 -1 -18)" fill="#e6f3fd" stroke="#14284b" stroke-width="2.6"/>
  <path d="M-21 6 C-21 -8 -9 -13 3 -11 C10 -10 13 -4 12 3 C11 13 2 18 -8 17 C-16 16 -21 13 -21 6 Z" fill="#ffc531"/><clipPath id="cb"><path d="M-21 6 C-21 -8 -9 -13 3 -11 C10 -10 13 -4 12 3 C11 13 2 18 -8 17 C-16 16 -21 13 -21 6 Z"/></clipPath>
  <g clip-path="url(#cb)"><path d="M-16 -16 Q-12 4 -17 22 L-10 22 Q-5 4 -9 -16 Z M-3 -16 Q2 4 -4 22 L4 22 Q9 4 5 -16 Z" fill="#14284b"/></g>
  <path d="M-21 6 C-21 -8 -9 -13 3 -11 C10 -10 13 -4 12 3 C11 13 2 18 -8 17 C-16 16 -21 13 -21 6 Z" fill="none" stroke="#14284b" stroke-width="2.6"/>
  <path d="M13 -11 Q13 -19 18 -22 M20 -9 Q24 -16 29 -16" stroke="#14284b" stroke-width="2.6" fill="none" stroke-linecap="round"/><circle cx="18.6" cy="-22.6" r="2.4" fill="#14284b"/><circle cx="29.4" cy="-16.2" r="2.4" fill="#14284b"/>
  <circle cx="15" cy="1" r="12" fill="#ffc531" stroke="#14284b" stroke-width="2.6"/>
  <circle cx="13.5" cy="-1" r="2.1" fill="#14284b"/><circle cx="21" cy="0" r="2.1" fill="#14284b"/><path d="M12.5 5 Q16.5 9.5 20.5 5.6" stroke="#14284b" stroke-width="2.2" fill="none" stroke-linecap="round"/></g>
</svg>
FORAGER_ICON_EOF
      chmod 644 "$icon_file.new" && mv -f "$icon_file.new" "$icon_file"
  } || {
    rm -f "$icon_file.new"
    echo "Could not install Forager's icon; the menu entry will show a plain one." >&2
    return 0
  }
  if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -q -t "$data_dir/icons/hicolor" >/dev/null 2>&1 || true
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
  local arch file work cosign out
  arch=$(arch_name)
  file=forager-web-$arch
  refuse_while_running
  refuse_withdrawn_release
  work=$(mktemp -d)
  # shellcheck disable=SC2064  # expanded now on purpose: the variable is local
  trap "rm -rf '$work'" EXIT
  fetch "$work/$file" "$base"
  fetch "$work/$file.sha256" "$base"
  fetch "$work/$file.sigstore.json" "$base"
  (cd "$work" && sha256sum --check --status "$file.sha256") ||
    die "the checksum of $file does not match. Nothing was installed."
  # The checksum comes from the same place as the program, so it only shows
  # that the download is whole. The signature shows who built it.
  find_cosign "$work"
  out=$(signature_holds "$work" "$work/$file" "$work/$file.sigstore.json" 2>&1) || {
    echo "$out" >&2
    die "could not verify that Forager's release workflow signed $file. Nothing was installed."
  }
  mkdir -p "$bin_dir"
  install -m 755 "$work/$file" "$program.new"
  mv -f "$program.new" "$program"
  write_icon
  write_desktop_entry
  echo "Forager is installed in $program."
  case ":$PATH:" in *":$bin_dir:"*) ;; *) echo "Add $bin_dir to your PATH to start it from a terminal." ;; esac
  if [[ -z ${DISPLAY:-}${WAYLAND_DISPLAY:-} ]]; then
    echo "This computer has no desktop. Run 'forager-web' and open the address it prints."
  fi
}

# Whether an API key is saved for an AI tool, from the list beside Forager's
# settings that names the saved ones. The keys themselves are in the desktop's
# password store, which this script never touches: read before the settings
# go, so the person can be told what stays behind.
saved_keys() {
  local names=$config_dir/forager/tool-keys.json
  [[ -f $names ]] && grep -qE '"[A-Z][A-Z0-9_]*"' "$names"
}

uninstall_forager() {
  local keep=$1 had_keys=
  refuse_while_running
  saved_keys && had_keys=1
  rm -f "$program" "$program.new" "$desktop_file" "$autostart_file" "$icon_file" "$icon_file.new"
  if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$(dirname "$desktop_file")" >/dev/null 2>&1 || true
  fi
  if [[ $keep != keep ]]; then
    rm -rf "$config_dir/forager" "$data_dir/forager" "$state_dir/forager"
  fi
  echo "Forager is removed."
  if [[ $keep == keep ]]; then echo "Your settings are kept."; fi
  if [[ -n $had_keys ]]; then
    echo "The API keys saved for AI tools stay in this desktop's password store."
    echo "Remove them with: secret-tool clear app io.github.hivecommons.Forager"
  fi
}

self_test() {
  local t arch fail=0 out status
  t=$(mktemp -d)
  # shellcheck disable=SC2064  # expanded now on purpose: the variable is local
  trap "rm -rf '$t'" EXIT
  arch=$(arch_name)
  mkdir -p "$t/rel" "$t/home" "$t/bin" "$t/cosign"
  printf '#!/bin/sh\necho forager\n' >"$t/rel/forager-web-$arch"
  # A stand-in for cosign: a bundle here is the signed file's checksum and its
  # signer. --self-test-signature runs the real one.
  cat >"$t/bin/cosign" <<'COSIGN'
#!/usr/bin/env bash
if [[ $1 == version ]]; then echo '{ "gitVersion": "v3.0.0" }'; exit; fi
[[ $# == 8 && "$1 $2 $4 $6" == "verify-blob --bundle --certificate-identity-regexp --certificate-oidc-issuer" ]] || exit 9
[[ $7 == https://token.actions.githubusercontent.com ]] || exit 9
read -r sum by <"$3"
[[ $sum == "$(sha256sum <"$8" | cut -d' ' -f1)" && $by =~ $5 ]]
COSIGN
  chmod 755 "$t/bin/cosign"
  local workflow=https://github.com/hivecommons/forager/.github/workflows/release.yml
  sign() {
    (cd "$t/rel" && sha256sum "forager-web-$arch" >"forager-web-$arch.sha256" &&
      echo "$(cut -d' ' -f1 "forager-web-$arch.sha256") $1" >"forager-web-$arch.sigstore.json")
  }
  sign "$workflow@refs/tags/v0.1.0"
  # The withdrawn-release list the install checks: empty at first, filled in
  # for the refusal below. The latest release answers v0.1.0.
  printf '%s\n' '{"schema":1,"known_bad":[]}' >"$t/known-bad.json"
  printf '%s\n' '{"tag_name":"v0.1.0"}' >"$t/latest.json"
  local run=(env -i PATH="$t/bin:$PATH" HOME="$t/home" FORAGER_RELEASE_URL="file://$t/rel" \
    FORAGER_COSIGN_URL="file://$t/cosign" \
    FORAGER_KNOWN_BAD_URL="file://$t/known-bad.json" \
    FORAGER_LATEST_URL="file://$t/latest.json" bash "$0")
  check() { if ! "$@"; then echo "FAIL: $*" >&2; fail=1; fi; }
  local desk=$t/home/.local/share/applications/io.github.hivecommons.Forager.desktop

  "${run[@]}" >/dev/null || fail=1
  check test -x "$t/home/.local/bin/forager-web"
  check grep -q 'x-scheme-handler/forager' "$desk"
  local icon=$t/home/.local/share/icons/hicolor/scalable/apps/io.github.hivecommons.Forager.svg
  check grep -q '<svg' "$icon"
  check grep -q "Exec=$t/home/.local/bin/forager-web %u" "$desk"

  # Running again updates; settings stay.
  mkdir -p "$t/home/.config/forager" && echo keep >"$t/home/.config/forager/settings.json"
  "${run[@]}" >/dev/null || fail=1
  check test -f "$t/home/.config/forager/settings.json"
  check grep -q '<svg' "$icon"

  # A bad checksum installs nothing and leaves the old program in place.
  echo tampered >>"$t/rel/forager-web-$arch"
  status=0; out=$("${run[@]}" 2>&1) || status=$?
  if [[ $status == 0 ]]; then echo "FAIL: bad checksum accepted" >&2; fail=1; fi
  check test "$status" -eq 1
  check grep -q 'checksum' <<<"$out"
  check grep -q forager "$t/home/.local/bin/forager-web"
  check test "$(grep -c tampered "$t/home/.local/bin/forager-web")" = 0

  # Nor does a file with a matching checksum that this repository's release
  # workflow did not sign for a version tag, or that has no signature.
  refused() {
    status=0; out=$("${run[@]}" 2>&1) || status=$?
    check test "$status" -eq 1
    check grep -q "$1" <<<"$out"
    check test "$(grep -c tampered "$t/home/.local/bin/forager-web")" = 0
  }
  local other
  for other in "$workflow@refs/heads/main" \
    "${workflow/release.yml/ci.yml}@refs/tags/v0.1.0" \
    "${workflow/hivecommons/evil}@refs/tags/v0.1.0" \
    "https://evil.example/$workflow@refs/tags/v0.1.0"; do
    sign "$other"
    refused 'release workflow signed'
  done
  sign "$workflow@refs/tags/v0.1.0"
  echo "0000 $workflow@refs/tags/v0.1.0" >"$t/rel/forager-web-$arch.sigstore.json"
  refused 'release workflow signed'
  rm "$t/rel/forager-web-$arch.sigstore.json"
  refused 'could not download forager-web-.*sigstore.json'

  # Without cosign 3, a downloaded cosign that is not the pinned one never
  # runs, and nothing is installed.
  sign "$workflow@refs/tags/v0.1.0"
  sed -i 's/v3\.0\.0/v2.6.0/' "$t/bin/cosign"
  printf '#!/bin/sh\n: >"%s"\n' "$t/cosign-ran" | tee "$t/cosign/cosign-linux-amd64" >"$t/cosign/cosign-linux-arm64"
  refused 'the checksum of cosign-linux-'
  check test ! -e "$t/cosign-ran"
  sed -i 's/v2\.6\.0/v3.0.0/' "$t/bin/cosign"

  # A release the maintainers withdrew is not installed: the list names the
  # latest release, the run fails saying what to install instead, and the
  # old program stays in place.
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
  env -i PATH="$t/bin:$PATH" HOME="$t/home" FORAGER_RELEASE_URL="file://$t/rel" \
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
  check test ! -e "$icon"
  check test ! -e "$t/home/.config/autostart/io.github.hivecommons.Forager.desktop"
  check test -f "$t/home/.config/forager/settings.json"
  "${run[@]}" --uninstall >/dev/null || fail=1
  check test ! -e "$t/home/.config/forager"

  # A saved API key outlives the removal: the person is told the keys stay in
  # the desktop's password store and how to remove them, and no key is
  # removed by the uninstall itself.
  "${run[@]}" >/dev/null || fail=1
  mkdir -p "$t/home/.config/forager"
  printf '%s\n' '{"claude-code":["ANTHROPIC_API_KEY"]}' >"$t/home/.config/forager/tool-keys.json"
  status=0; out=$("${run[@]}" --uninstall 2>&1) || status=$?
  check test "$status" -eq 0
  check grep -q 'password store' <<<"$out"
  check grep -q 'secret-tool clear app io.github.hivecommons.Forager' <<<"$out"
  check test ! -e "$t/home/.config/forager"

  # With no key saved, nothing is said about keys.
  "${run[@]}" >/dev/null || fail=1
  status=0; out=$("${run[@]}" --uninstall 2>&1) || status=$?
  check test "$status" -eq 0
  if grep -q 'key' <<<"$out"; then echo "FAIL: keys named with none saved" >&2; fail=1; fi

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

# The real cosign, on the bundle the forager-core tests use, which a person
# signed: both pinned checksums hold, a right signature is accepted, and one
# that is not from the release workflow is refused.
self_test_signature() {
  local t cosign bundle
  bundle=$(dirname "$0")/../crates/forager-core/tests/hive_fixtures/cosign_v3_blob.sigstore.json
  t=$(mktemp -d)
  # shellcheck disable=SC2064  # expanded now on purpose: the variable is local
  trap "rm -rf '$t'" EXIT
  fetch_cosign "$t" x86_64
  fetch_cosign "$t" aarch64
  fetch_cosign "$t" "$(arch_name)"
  echo 'test content for cosign' >"$t/signed"
  echo 'another file' >"$t/other"
  if signature_holds "$t" "$t/signed" "$bundle"; then die "a person's signature was accepted."; fi
  local signer='@' issuer=https://github.com/login/oauth
  signature_holds "$t" "$t/signed" "$bundle" || die "a right signature was refused."
  if signature_holds "$t" "$t/other" "$bundle"; then die "another file's signature was accepted."; fi
  echo "install.sh signature self-test passed"
}

usage() { echo "Usage: $0 [--uninstall [--keep-settings]] | --self-test | --self-test-signature" >&2; }

case ${1:-} in
  --self-test) [[ $# -eq 1 ]] || { usage; exit 2; }; self_test ;;
  --self-test-signature) [[ $# -eq 1 ]] || { usage; exit 2; }; self_test_signature ;;
  --uninstall)
    case ${2:-} in
      '') [[ $# -eq 1 ]] || { usage; exit 2; }; uninstall_forager remove ;;
      --keep-settings) [[ $# -eq 2 ]] || { usage; exit 2; }; uninstall_forager keep ;;
      *) usage; exit 2 ;;
    esac ;;
  '') install_forager ;;
  *) usage; exit 2 ;;
esac
