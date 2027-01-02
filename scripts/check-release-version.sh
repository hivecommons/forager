#!/usr/bin/env bash
# Check that a release tag matches the versions in Cargo.toml and package.json.
set -euo pipefail

check() {
  local tag=$1 root=${2:-.}
  if [[ ! $tag =~ ^v([0-9]+\.[0-9]+\.[0-9]+)(-[0-9A-Za-z.-]+)?$ ]]; then
    echo "Tag '$tag' is not vYYYY.M.N or vYYYY.M.N-suffix." >&2
    return 1
  fi
  local want=${BASH_REMATCH[1]} cargo npm status=0
  local year month count
  IFS=. read -r year month count <<<"$want"
  if [[ ! ($year =~ ^[1-9][0-9]{3}$ && $month =~ ^(1[0-2]|[1-9])$ \
    && $count =~ ^(0|[1-9][0-9]*)$) ]]; then
    echo "Version '$want' is not a year, a month and a count: the year is four" \
      "digits, the month is 1 to 12 without a leading zero, and the count" \
      "starts at 0 without a leading zero." >&2
    return 1
  fi
  cargo=$(sed -n '/^\[workspace\.package\]/,/^\[/s/^version = "\(.*\)"$/\1/p' "$root/Cargo.toml") || return 1
  npm=$(sed -n 's/^  "version": "\(.*\)",$/\1/p' "$root/package.json" | head -n 1) || return 1
  local name value
  for name in Cargo.toml package.json; do
    case $name in
      Cargo.toml) value=$cargo ;;
      package.json) value=$npm ;;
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
  printf '[workspace]\n\n[workspace.package]\nversion = "2027.1.0"\n\n[profile.release]\n' > "$work/Cargo.toml"
  printf '{\n  "name": "forager",\n  "version": "2027.1.0",\n  "private": true\n}\n' > "$work/package.json"
  check v2027.1.0 "$work" || { echo 'self-test: v2027.1.0 should pass' >&2; return 1; }
  check v2027.1.0-rc "$work" || { echo 'self-test: v2027.1.0-rc should pass' >&2; return 1; }
  if check v2027.2.0 "$work" 2> /dev/null; then echo 'self-test: v2027.2.0 should fail' >&2; return 1; fi
  if check 2027.1.0 "$work" 2> /dev/null; then echo 'self-test: a tag without v should fail' >&2; return 1; fi
  # A number that is not a year, a month and a count is refused.
  for bad in v0.1.0 v0207.1.0 v2027.01.0 v2027.1.00 v2027.13.0 v2027.1; do
    if check "$bad" "$work" 2> /dev/null; then echo "self-test: $bad should fail" >&2; return 1; fi
  done
  sed -i 's/"version": "2027.1.0"/"version": "2027.2.0"/' "$work/package.json"
  if check v2027.1.0 "$work" 2> /dev/null; then echo 'self-test: a package.json mismatch should fail' >&2; return 1; fi
  sed -i 's/"version": "2027.2.0"/"version": "2027.1.0"/' "$work/package.json"
  sed -i 's/version = "2027.1.0"/version = "2027.2.0"/' "$work/Cargo.toml"
  if check v2027.1.0 "$work" 2> /dev/null; then echo 'self-test: a Cargo.toml mismatch should fail' >&2; return 1; fi
  sed -i 's/version = "2027.2.0"/version = "2027.1.0"/' "$work/Cargo.toml"
  echo 'check-release-version self-test passed.'
)

case ${1:-} in
  --self-test) [[ $# -eq 1 ]] || exit 2; self_test ;;
  '' | -*) echo "Usage: $0 <tag> [root] | --self-test" >&2; exit 2 ;;
  *) [[ $# -le 2 ]] || exit 2; check "$@" ;;
esac
