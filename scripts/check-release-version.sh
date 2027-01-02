#!/usr/bin/env bash
# Check that a release tag matches the versions in Cargo.toml and package.json,
# and that no other tag already carries the tag's number.
set -euo pipefail

# The tags the origin of $1 already carries, without the peeled ^{} lines
# that annotated tags get. The remote is the authority: a checkout's own tags
# can be stale, and the release workflow checks a shallow checkout that has
# none at all.
remote_tags() {
  local out
  out=$(git -C "$1" ls-remote --tags origin) || return 1
  printf '%s\n' "$out" \
    | awk '$2 ~ /^refs\/tags\// && $2 !~ /\^\{\}$/ { print substr($2, 11) }'
}

# The number a tag carries, without the leading v and any -suffix: the test
# build v2027.1.0-rc and the full release v2027.1.0 both carry 2027.1.0.
tag_core() {
  local tag=$1
  [[ $tag =~ ^v([0-9]+\.[0-9]+\.[0-9]+) ]] || return 1
  printf '%s\n' "${BASH_REMATCH[1]}"
}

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
  # Every published build has a number of its own, test builds too, so no
  # other tag may carry the number this tag wants: a full release numbered
  # like a published test build compares equal to it, and the daily update
  # check, which only advertises strictly newer versions, would never offer
  # the release to anyone on the test build. The tag itself is excepted, so
  # the workflow can check the tag it runs on.
  local tags name core
  if ! tags=$(remote_tags "$root"); then
    echo "Cannot list the tags of the origin of '$root', so cannot check" \
      "that no other tag already carries $tag's number." >&2
    return 1
  fi
  while IFS= read -r name; do
    [[ $name == "$tag" ]] && continue
    core=$(tag_core "$name") || continue
    if [[ $core == "$want" ]]; then
      echo "$tag cannot take the number of $name: every published build has" \
        "a number of its own, test builds too, so cut the next count." >&2
      status=1
    fi
  done <<<"$tags"
  return "$status"
}

self_test() (
  local work
  work=$(mktemp -d)
  trap 'rm -rf "$work"' EXIT
  # A checkout of the number a published test build already took, as main
  # was at v2027.1.0-rc: the manifests say 2027.1.0, the number of that tag.
  printf '[workspace]\n\n[workspace.package]\nversion = "2027.1.0"\n\n[profile.release]\n' > "$work/Cargo.toml"
  printf '{\n  "name": "forager",\n  "version": "2027.1.0",\n  "private": true\n}\n' > "$work/package.json"
  # A directory that is not a git checkout cannot say whether the number is
  # taken, so the check refuses the tag rather than guess.
  if check v2027.1.0-rc "$work" 2> /dev/null; then echo 'self-test: a directory without an origin should fail' >&2; return 1; fi
  git init -q -b main "$work"
  git -C "$work" -c user.email=self-test@example.com -c user.name=self-test \
    commit -q --allow-empty -m 'self-test'
  git -C "$work" remote add origin "$work"
  git -C "$work" tag v2027.1.0-rc
  # The workflow runs on the tag itself, so the tag is excepted from the
  # taken-number check.
  check v2027.1.0-rc "$work" || { echo 'self-test: v2027.1.0-rc should pass' >&2; return 1; }
  # Another tag on the same number is refused, a full release and a test
  # build alike.
  if check v2027.1.0 "$work" 2> /dev/null; then echo 'self-test: v2027.1.0 should fail, v2027.1.0-rc took the number' >&2; return 1; fi
  if check v2027.1.0-beta "$work" 2> /dev/null; then echo 'self-test: v2027.1.0-beta should fail, v2027.1.0-rc took the number' >&2; return 1; fi
  # The next count is free once the manifests carry it.
  sed -i 's/"version": "2027.1.0"/"version": "2027.1.1"/' "$work/package.json"
  sed -i 's/version = "2027.1.0"/version = "2027.1.1"/' "$work/Cargo.toml"
  check v2027.1.1 "$work" || { echo 'self-test: v2027.1.1 should pass' >&2; return 1; }
  check v2027.1.1-rc "$work" || { echo 'self-test: v2027.1.1-rc should pass' >&2; return 1; }
  if check v2027.2.0 "$work" 2> /dev/null; then echo 'self-test: v2027.2.0 should fail' >&2; return 1; fi
  if check 2027.1.1 "$work" 2> /dev/null; then echo 'self-test: a tag without v should fail' >&2; return 1; fi
  # A number that is not a year, a month and a count is refused.
  for bad in v0.1.0 v0207.1.0 v2027.01.0 v2027.1.00 v2027.13.0 v2027.1; do
    if check "$bad" "$work" 2> /dev/null; then echo "self-test: $bad should fail" >&2; return 1; fi
  done
  sed -i 's/"version": "2027.1.1"/"version": "2027.2.0"/' "$work/package.json"
  if check v2027.1.1 "$work" 2> /dev/null; then echo 'self-test: a package.json mismatch should fail' >&2; return 1; fi
  sed -i 's/"version": "2027.2.0"/"version": "2027.1.1"/' "$work/package.json"
  sed -i 's/version = "2027.1.1"/version = "2027.2.0"/' "$work/Cargo.toml"
  if check v2027.1.1 "$work" 2> /dev/null; then echo 'self-test: a Cargo.toml mismatch should fail' >&2; return 1; fi
  sed -i 's/version = "2027.2.0"/version = "2027.1.1"/' "$work/Cargo.toml"
  echo 'check-release-version self-test passed.'
)

case ${1:-} in
  --self-test) [[ $# -eq 1 ]] || exit 2; self_test ;;
  '' | -*) echo "Usage: $0 <tag> [root] | --self-test" >&2; exit 2 ;;
  *) [[ $# -le 2 ]] || exit 2; check "$@" ;;
esac
