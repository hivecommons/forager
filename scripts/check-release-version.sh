#!/usr/bin/env bash
# Check that a release tag matches the version Forager reports.
#   scripts/check-release-version.sh <tag> [root]   tag is vX.Y.Z or vX.Y.Z-suffix
#   scripts/check-release-version.sh --self-test
# Exit status: 0 when the tag matches all three files, 1 when it does not,
# 2 on usage errors.
set -euo pipefail

check() {
  local tag=$1 root=${2:-.}
  if [[ ! $tag =~ ^v([0-9]+\.[0-9]+\.[0-9]+)(-[0-9A-Za-z.-]+)?$ ]]; then
    echo "Tag '$tag' is not vX.Y.Z or vX.Y.Z-suffix." >&2
    return 1
  fi
  local want=${BASH_REMATCH[1]} cargo npm meta status=0
  cargo=$(sed -n '/^\[workspace\.package\]/,/^\[/s/^version = "\(.*\)"$/\1/p' "$root/Cargo.toml") || return 1
  npm=$(sed -n 's/^  "version": "\(.*\)",$/\1/p' "$root/package.json" | head -n 1) || return 1
  meta=$(grep -o -m 1 '<release version="[^"]*"' \
    "$root/flatpak/io.github.hivecommons.Forager.metainfo.xml" | cut -d '"' -f 2 || true)
  local name value
  for name in Cargo.toml package.json metainfo; do
    case $name in
      Cargo.toml) value=$cargo ;;
      package.json) value=$npm ;;
      metainfo) value=$meta ;;
    esac
    if [[ $value != "$want" ]]; then
      echo "$tag needs version $want, but $name says '${value}'." >&2
      status=1
    fi
  done
  return "$status"
}

self_test() (
  local work
  work=$(mktemp -d)
  trap 'rm -rf "$work"' EXIT
  mkdir -p "$work/flatpak"
  printf '[workspace]\n\n[workspace.package]\nversion = "0.1.0"\n\n[profile.release]\n' > "$work/Cargo.toml"
  printf '{\n  "name": "forager",\n  "version": "0.1.0",\n  "private": true\n}\n' > "$work/package.json"
  printf '<releases>\n  <release version="0.1.0" date="2026-12-16"/>\n  <release version="0.0.9"/>\n</releases>\n' \
    > "$work/flatpak/io.github.hivecommons.Forager.metainfo.xml"
  check v0.1.0 "$work" || { echo 'self-test: v0.1.0 should pass' >&2; return 1; }
  check v0.1.0-test.1 "$work" || { echo 'self-test: v0.1.0-test.1 should pass' >&2; return 1; }
  if check v0.2.0 "$work" 2> /dev/null; then echo 'self-test: v0.2.0 should fail' >&2; return 1; fi
  if check 0.1.0 "$work" 2> /dev/null; then echo 'self-test: a tag without v should fail' >&2; return 1; fi
  sed -i 's/"version": "0.1.0"/"version": "0.2.0"/' "$work/package.json"
  if check v0.1.0 "$work" 2> /dev/null; then echo 'self-test: a package.json mismatch should fail' >&2; return 1; fi
  sed -i 's/"version": "0.2.0"/"version": "0.1.0"/' "$work/package.json"
  sed -i 's/version = "0.1.0"/version = "0.2.0"/' "$work/Cargo.toml"
  if check v0.1.0 "$work" 2> /dev/null; then echo 'self-test: a Cargo.toml mismatch should fail' >&2; return 1; fi
  sed -i 's/version = "0.2.0"/version = "0.1.0"/' "$work/Cargo.toml"
  # Even if an older release matches the tag, only the first release counts.
  sed -i -e 's/version="0.1.0"/version="0.2.0"/' -e 's/version="0.0.9"/version="0.1.0"/' \
    "$work/flatpak/io.github.hivecommons.Forager.metainfo.xml"
  if check v0.1.0 "$work" 2> /dev/null; then echo 'self-test: a metainfo mismatch should fail' >&2; return 1; fi
  echo 'check-release-version self-test passed.'
)

case ${1:-} in
  --self-test) [[ $# -eq 1 ]] || exit 2; self_test ;;
  '' | -*) echo "Usage: $0 <tag> [root] | --self-test" >&2; exit 2 ;;
  *) [[ $# -le 2 ]] || exit 2; check "$@" ;;
esac
