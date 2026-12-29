#!/usr/bin/env bash
# Check that the Homebrew tap — the supported install channel — pins the
# release it should carry. While the cask pins a pre-release, that is the
# newest release of any kind, because scripts/bump-tap.sh proposes every tag
# until the cask pins a final one; after that it is the newest final release,
# which a pre-release never follows. Fails only once the tap has been serving
# an older version for longer than a grace period, so a stuck tap pull
# request is a visible, tracked signal instead of a silent log line.
#   scripts/check-tap-version.sh <cask file> <releases file> [grace hours]
#   scripts/check-tap-version.sh --self-test
# The releases file holds one "<tag> <y|n> <published at>" line per published
# release, y marking a pre-release; the line order does not matter. The grace
# period defaults to 48 hours. Exit status: 0 when the tap is current or
# within the grace period, 1 when it is stale or an input is unreadable,
# 2 on usage errors.
set -euo pipefail
export LC_ALL=C

vercmp() { # vercmp <a> <b>: prints -1, 0 or 1 for vX.Y.Z or vX.Y.Z-suffix
  local a=${1#v} b=${2#v}
  local re='^([0-9]+)\.([0-9]+)\.([0-9]+)(-([0-9A-Za-z.-]+))?$'
  [[ $a =~ $re ]] || { echo "Version '$1' is not vX.Y.Z or vX.Y.Z-suffix." >&2; return 1; }
  local am=${BASH_REMATCH[1]} aj=${BASH_REMATCH[2]} ap=${BASH_REMATCH[3]} as=${BASH_REMATCH[5]}
  [[ $b =~ $re ]] || { echo "Version '$2' is not vX.Y.Z or vX.Y.Z-suffix." >&2; return 1; }
  local bm=${BASH_REMATCH[1]} bj=${BASH_REMATCH[2]} bp=${BASH_REMATCH[3]} bs=${BASH_REMATCH[5]}
  # 10# reads "08" as ten, not octal. The numbers decide first, so 0.10.0
  # counts as newer than 0.9.0.
  if ((10#$am != 10#$bm)); then ((10#$am < 10#$bm)) && echo -1 || echo 1; return 0; fi
  if ((10#$aj != 10#$bj)); then ((10#$aj < 10#$bj)) && echo -1 || echo 1; return 0; fi
  if ((10#$ap != 10#$bp)); then ((10#$ap < 10#$bp)) && echo -1 || echo 1; return 0; fi
  # Same numbers: without a suffix sorts above with one, and two suffixes
  # compare as strings, which separates rc1 from rc2.
  if [[ -z $as && -z $bs ]]; then echo 0
  elif [[ -z $as ]]; then echo 1
  elif [[ -z $bs ]]; then echo -1
  elif [[ $as == "$bs" ]]; then echo 0
  elif [[ $as < $bs ]]; then echo -1
  else echo 1
  fi
}

check() {
  local cask=$1 releases=$2 grace=${3:-48}
  local pinned
  pinned=$(sed -nE 's/^  version "([^"]+)"$/\1/p' "$cask")
  [[ -n $pinned ]] || { echo "$cask has no version line." >&2; return 1; }
  [[ $pinned =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$ ]] ||
    { echo "The cask pins '$pinned', not X.Y.Z or X.Y.Z-suffix." >&2; return 1; }

  # The release the tap should carry, newest first among the eligible lines.
  local best_tag='' best_at='' tag pre at order
  while IFS=$'\t' read -r tag pre at; do
    [[ -n ${tag:-} ]] || continue
    [[ $pre == y || $pre == n ]] || { echo "Bad line '$tag $pre $at' in $releases." >&2; return 1; }
    # A cask that pins a final release is never offered a pre-release, so a
    # pre-release line cannot be the version the tap should move to.
    [[ $pinned == *-* || $pre == n ]] || continue
    if [[ -z $best_tag ]]; then
      best_tag=$tag best_at=$at
    else
      order=$(vercmp "$tag" "$best_tag") || return 1
      if [[ $order == 1 ]]; then best_tag=$tag best_at=$at; fi
    fi
  done < "$releases"

  if [[ -z $best_tag ]]; then
    echo "No release the tap should carry beyond $pinned; nothing to check."
    return 0
  fi
  order=$(vercmp "v$pinned" "$best_tag") || return 1
  if [[ $order != -1 ]]; then
    echo "The tap pins $pinned, at least as new as $best_tag."
    return 0
  fi

  local now published
  now=$(date +%s)
  published=$(date -d "$best_at" +%s) ||
    { echo "Cannot read the publish time '$best_at'." >&2; return 1; }
  local age=$(( (now - published) / 3600 ))
  if (( age <= grace )); then
    echo "The tap still pins $pinned, but $best_tag was published ${age} h ago, within the ${grace} h grace period for the tap's pull request."
    return 0
  fi
  {
    echo "The tap pins $pinned, but $best_tag was published ${age} h ago, past the ${grace} h grace period."
    echo "brew upgrade keeps serving $pinned. Re-run the tap job of the release workflow, or bump the cask by hand as docs/releasing.md, 'The Homebrew tap', describes."
  } >&2
  return 1
}

self_test() (
  work=$(mktemp -d)
  trap 'rm -rf "$work"' EXIT
  fail() { echo "self-test: $1" >&2; exit 1; }
  cask=$work/forager.rb
  pin() { # pin <version>: what the tap's main has
    printf 'cask "forager" do\n  version "%s"\n  sha256 arm64_linux:  "x",\n         x86_64_linux: "y"\nend\n' \
      "$1" > "$cask"
  }
  releases=$work/releases.tsv
  old=$(date -u -d '100 hours ago' +%Y-%m-%dT%H:%M:%SZ)
  fresh=$(date -u -d '10 hours ago' +%Y-%m-%dT%H:%M:%SZ)

  pin 0.2.0
  printf 'v0.2.0\tn\t%s\nv0.1.0\tn\t%s\n' "$old" "$old" > "$releases"
  check "$cask" "$releases" > /dev/null || fail 'the newest final release should pass'
  pin 0.1.0
  check "$cask" "$releases" > /dev/null 2>&1 && fail 'a tap older than the newest final release should fail'
  printf 'v0.2.0\tn\t%s\n' "$fresh" > "$releases"
  check "$cask" "$releases" > /dev/null || fail 'a release within the grace period should pass'
  check "$cask" "$releases" 5 > /dev/null 2>&1 && fail 'a custom grace period of 5 h should fail'
  printf 'v0.1.0\tn\t%s\nv0.2.0\tn\t%s\n' "$old" "$old" > "$releases"
  check "$cask" "$releases" > /dev/null 2>&1 && fail 'the line order of the releases file should not matter'
  printf 'v0.10.0\tn\t%s\n' "$old" > "$releases"
  pin 0.9.0
  check "$cask" "$releases" > /dev/null 2>&1 && fail '0.10.0 should count as newer than 0.9.0'

  # While the cask pins a pre-release, every newer tag is expected, a final
  # release included; and a same-numbered final release is newer than its
  # pre-release.
  pin 0.1.0-rc1
  printf 'v0.1.0-rc2\ty\t%s\nv0.1.0-rc1\ty\t%s\n' "$old" "$old" > "$releases"
  check "$cask" "$releases" > /dev/null 2>&1 && fail 'a stale pre-release pin should fail'
  printf 'v0.1.0\tn\t%s\n' "$old" > "$releases"
  check "$cask" "$releases" > /dev/null 2>&1 && fail 'a final release should reach a pre-release pin'
  pin 0.2.0-rc1
  printf 'v0.2.0\tn\t%s\n' "$old" > "$releases"
  check "$cask" "$releases" > /dev/null 2>&1 && fail 'a final release should count as newer than its pre-release'
  # Once the cask pins a final release, a newer pre-release is not expected.
  pin 0.2.0
  printf 'v0.2.1-rc1\ty\t%s\nv0.2.0\tn\t%s\n' "$old" "$old" > "$releases"
  check "$cask" "$releases" > /dev/null || fail 'a newer pre-release should not be expected after a final release'
  pin 0.1.0-rc2
  printf 'v0.1.0-rc2\ty\t%s\n' "$old" > "$releases"
  check "$cask" "$releases" > /dev/null || fail 'the pinned pre-release itself should pass'

  : > "$releases"
  check "$cask" "$releases" > /dev/null || fail 'no releases should pass'
  printf 'cask "forager" do\nend\n' > "$cask"
  if check "$cask" "$releases" 2> /dev/null; then fail 'a cask without a version line should fail'; fi
  echo 'check-tap-version self-test passed.'
)

case ${1:-} in
  --self-test) [[ $# -eq 1 ]] || exit 2; self_test ;;
  '' | -*) echo "Usage: $0 <cask file> <releases file> [grace hours] | --self-test" >&2; exit 2 ;;
  *) [[ $# -eq 2 || $# -eq 3 ]] || { echo "Usage: $0 <cask file> <releases file> [grace hours] | --self-test" >&2; exit 2; }
    check "$@" ;;
esac
