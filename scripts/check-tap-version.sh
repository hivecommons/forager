#!/usr/bin/env bash
# Check that the Homebrew tap — the supported install channel — pins the
# release it should carry. While the cask pins a pre-release, that is the
# newest release of any kind, because scripts/bump-tap.sh proposes every tag
# until the cask pins a final one; after that it is the newest final release,
# which a pre-release never follows. Fails only once the tap has been serving
# an older version for longer than a grace period, so a stuck tap pull
# request is a visible, tracked signal instead of a silent log line. It fails
# the same way once the cask has pinned a withdrawn version for longer than
# that, and never expects the tap to carry one.
#   scripts/check-tap-version.sh <cask file> <releases file> <withdrawal list> [grace hours]
#   scripts/check-tap-version.sh --self-test
# The releases file holds one "<tag> <y|n> <published at>" line per published
# release, y marking a pre-release; the line order does not matter. The
# withdrawal list is known-bad-releases.json. Its git history says when a
# version was withdrawn, so it needs a full clone; without that history there
# is no grace period for a withdrawn pin. The grace period defaults to 48
# hours. Exit status: 0 when the tap is current or within the grace period,
# 1 when it is stale, serves a withdrawn version or an input is unreadable,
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

core() { # core <version>: what the app compares with a listed one, so no v, suffix or trailing .0
  local v=${1#v}
  v=${v%%[-+]*}
  while [[ $v == *.0 ]]; do v=${v%.0}; done
  echo "$v"
}

listed_versions() { # the versions the withdrawal list on stdin names, one core per line
  local versions version
  versions=$(jq -er 'if .schema == 1 and (.known_bad | type) == "array"
    then [.known_bad[].version] | join("\n")
    else error("not a schema 1 withdrawal list") end') || return 1
  while read -r version; do
    if [[ -n $version ]]; then core "$version"; fi
  done <<< "$versions"
}

is_listed() { # is_listed <version> <listed versions>
  grep -qxF -- "$(core "$1")" <<< "$2"
}

# The time of the oldest commit in the unbroken run, up to the newest, whose
# list names the version: a later edit of the list does not restart the grace
# period. Prints nothing when the history cannot tell.
listed_since() { # listed_since <withdrawal list> <version>
  local dir name=${1##*/} sha at versions since=''
  dir=$(dirname "$1")
  # A shallow clone's oldest commit would pass for the one that listed it.
  [[ $(git -C "$dir" rev-parse --is-shallow-repository 2> /dev/null) == false ]] || return 0
  while read -r sha at; do
    versions=$(git -C "$dir" show "$sha:./$name" 2> /dev/null | listed_versions 2> /dev/null) || break
    is_listed "$2" "$versions" || break
    since=$at
  done < <(git -C "$dir" log --first-parent --format='%H %cI' -- "$name")
  echo "$since"
}

check() {
  local cask=$1 releases=$2 list=$3 grace=${4:-48}
  local pinned
  pinned=$(sed -nE 's/^  version "([^"]+)"$/\1/p' "$cask")
  [[ -n $pinned ]] || { echo "$cask has no version line." >&2; return 1; }
  [[ $pinned =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$ ]] ||
    { echo "The cask pins '$pinned', not X.Y.Z or X.Y.Z-suffix." >&2; return 1; }

  local withdrawn now
  withdrawn=$(listed_versions < "$list") ||
    { echo "Cannot read the withdrawal list $list." >&2; return 1; }
  now=$(date +%s)

  if is_listed "$pinned" "$withdrawn"; then
    local since listed_for='' when='at a time its git history does not show'
    since=$(listed_since "$list" "$pinned")
    if [[ -n $since ]]; then
      since=$(date -d "$since" +%s) || return 1
      listed_for=$(( (now - since) / 3600 ))
      when="${listed_for} h ago"
    fi
    if [[ -n $listed_for ]] && (( listed_for <= grace )); then
      echo "The tap still pins $pinned, which was withdrawn $when, within the ${grace} h grace period for the tap's pull request."
    else
      if [[ -n ${GITHUB_OUTPUT:-} ]]; then
        printf 'withdrawn=%s\n' "$pinned" >> "$GITHUB_OUTPUT"
      fi
      {
        echo "The tap pins $pinned, which was withdrawn $when; the grace period is ${grace} h."
        echo "brew install and brew upgrade keep serving it. Revert the cask's bump in a pull request on the tap, as docs/releasing.md, 'Handle a failed release', describes."
      } >&2
      return 1
    fi
  fi

  # The release the tap should carry, newest first among the eligible lines.
  local best_tag='' best_at='' tag pre at order
  while IFS=$'\t' read -r tag pre at; do
    [[ -n ${tag:-} ]] || continue
    [[ $pre == y || $pre == n ]] || { echo "Bad line '$tag $pre $at' in $releases." >&2; return 1; }
    # A cask that pins a final release is never offered a pre-release, so a
    # pre-release line cannot be the version the tap should move to.
    [[ $pinned == *-* || $pre == n ]] || continue
    if is_listed "$tag" "$withdrawn"; then continue; fi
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

  local published
  published=$(date -d "$best_at" +%s) ||
    { echo "Cannot read the publish time '$best_at'." >&2; return 1; }
  local age=$(( (now - published) / 3600 ))
  if (( age <= grace )); then
    echo "The tap still pins $pinned, but $best_tag was published ${age} h ago, within the ${grace} h grace period for the tap's pull request."
    return 0
  fi
  # Give the workflow the versions it needs for the issue without parsing stderr.
  if [[ -n ${GITHUB_OUTPUT:-} ]]; then
    printf 'pinned=%s\nexpected=%s\ngrace=%s\n' "$pinned" "$best_tag" "$grace" >> "$GITHUB_OUTPUT"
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
  GITHUB_OUTPUT=$work/outputs
  fail() { echo "self-test: $1" >&2; exit 1; }
  cask=$work/forager.rb
  pin() { # pin <version>: what the tap's main has
    printf 'cask "forager" do\n  version "%s"\n  sha256 arm64_linux:  "x",\n         x86_64_linux: "y"\nend\n' \
      "$1" > "$cask"
  }
  releases=$work/releases.tsv
  old=$(date -u -d '100 hours ago' +%Y-%m-%dT%H:%M:%SZ)
  fresh=$(date -u -d '10 hours ago' +%Y-%m-%dT%H:%M:%SZ)
  git init --quiet "$work/repo"
  list=$work/repo/known-bad-releases.json
  withdraw() { # withdraw <time> [<version> <install>]...: what the list says from that commit on
    local at=$1 entries=''
    shift
    while (($#)); do
      entries+="${entries:+,}{\"version\":\"$1\",\"install\":\"$2\"}"
      shift 2
    done
    printf '{"schema":1,"known_bad":[%s]}\n' "$entries" > "$list"
    git -C "$work/repo" add .
    GIT_COMMITTER_DATE=$at git -C "$work/repo" -c user.name=t -c user.email=t@example.com \
      -c commit.gpgsign=false commit --quiet --allow-empty -m list
  }
  withdraw "$old"

  pin 0.2.0
  printf 'v0.2.0\tn\t%s\nv0.1.0\tn\t%s\n' "$old" "$old" > "$releases"
  check "$cask" "$releases" "$list" > /dev/null || fail 'the newest final release should pass'
  pin 0.1.0
  check "$cask" "$releases" "$list" > /dev/null 2>&1 && fail 'a tap older than the newest final release should fail'
  [[ $(<"$GITHUB_OUTPUT") == $'pinned=0.1.0\nexpected=v0.2.0\ngrace=48' ]] ||
    fail 'the failure should report both versions and the grace period'
  printf 'v0.2.0\tn\t%s\n' "$fresh" > "$releases"
  check "$cask" "$releases" "$list" > /dev/null || fail 'a release within the grace period should pass'
  check "$cask" "$releases" "$list" 5 > /dev/null 2>&1 && fail 'a custom grace period of 5 h should fail'
  printf 'v0.1.0\tn\t%s\nv0.2.0\tn\t%s\n' "$old" "$old" > "$releases"
  check "$cask" "$releases" "$list" > /dev/null 2>&1 && fail 'the line order of the releases file should not matter'
  printf 'v0.10.0\tn\t%s\n' "$old" > "$releases"
  pin 0.9.0
  check "$cask" "$releases" "$list" > /dev/null 2>&1 && fail '0.10.0 should count as newer than 0.9.0'

  # While the cask pins a pre-release, every newer tag is expected, a final
  # release included; and a same-numbered final release is newer than its
  # pre-release.
  pin 0.1.0-rc1
  printf 'v0.1.0-rc2\ty\t%s\nv0.1.0-rc1\ty\t%s\n' "$old" "$old" > "$releases"
  check "$cask" "$releases" "$list" > /dev/null 2>&1 && fail 'a stale pre-release pin should fail'
  printf 'v0.1.0\tn\t%s\n' "$old" > "$releases"
  check "$cask" "$releases" "$list" > /dev/null 2>&1 && fail 'a final release should reach a pre-release pin'
  pin 0.2.0-rc1
  printf 'v0.2.0\tn\t%s\n' "$old" > "$releases"
  check "$cask" "$releases" "$list" > /dev/null 2>&1 && fail 'a final release should count as newer than its pre-release'
  # Once the cask pins a final release, a newer pre-release is not expected.
  pin 0.2.0
  printf 'v0.2.1-rc1\ty\t%s\nv0.2.0\tn\t%s\n' "$old" "$old" > "$releases"
  check "$cask" "$releases" "$list" > /dev/null || fail 'a newer pre-release should not be expected after a final release'
  pin 0.1.0-rc2
  printf 'v0.1.0-rc2\ty\t%s\n' "$old" > "$releases"
  check "$cask" "$releases" "$list" > /dev/null || fail 'the pinned pre-release itself should pass'

  : > "$releases"
  check "$cask" "$releases" "$list" > /dev/null || fail 'no releases should pass'

  # A withdrawn pin fails once the grace period has passed, though it is at
  # least as new as every release the tap should carry.
  printf 'v0.2.1\ty\t%s\nv0.2.0\tn\t%s\n' "$old" "$old" > "$releases"
  withdraw "$old" 0.2.1 0.2.0
  pin 0.2.0
  check "$cask" "$releases" "$list" > /dev/null || fail 'a pin off the withdrawal list should pass'
  pin 0.2.1
  : > "$GITHUB_OUTPUT"
  check "$cask" "$releases" "$list" > /dev/null 2>&1 && fail 'a pin on the withdrawal list should fail'
  [[ $(<"$GITHUB_OUTPUT") == 'withdrawn=0.2.1' ]] || fail 'the failure should report the withdrawn version'
  pin 0.2.1-rc1
  check "$cask" "$releases" "$list" > /dev/null 2>&1 && fail 'a suffix should not hide a withdrawn version'
  pin 0.2.1
  withdraw "$fresh" 0.2.1 0.2.2
  check "$cask" "$releases" "$list" > /dev/null 2>&1 && fail 'a later edit of the list should not restart the grace period'
  git clone --quiet --depth 1 "file://$work/repo" "$work/shallow"
  check "$cask" "$releases" "$work/shallow/known-bad-releases.json" > /dev/null 2>&1 &&
    fail 'a shallow clone should give no grace period'
  withdraw "$old"
  withdraw "$fresh" 0.2.1 0.2.0
  check "$cask" "$releases" "$list" > /dev/null || fail 'a fresh withdrawal should be within the grace period'
  check "$cask" "$releases" "$list" 5 > /dev/null 2>&1 && fail 'a custom grace period should apply to a withdrawal'
  # A withdrawn pin still within its grace period can be stale as well.
  printf 'v0.2.2\tn\t%s\n' "$old" > "$releases"
  check "$cask" "$releases" "$list" > /dev/null 2>&1 && fail 'a withdrawal in flight should not hide a stale tap'
  # After the revert, the withdrawn release is not the one to move to.
  pin 0.1.0-rc2
  printf 'v0.2.1\ty\t%s\nv0.1.0-rc2\ty\t%s\n' "$old" "$old" > "$releases"
  check "$cask" "$releases" "$list" > /dev/null || fail 'a withdrawn release should not be expected'

  echo '{"schema":2,"known_bad":[]}' > "$list"
  check "$cask" "$releases" "$list" > /dev/null 2>&1 && fail 'an unknown list schema should fail'
  : > "$list"
  check "$cask" "$releases" "$list" > /dev/null 2>&1 && fail 'an empty list file should fail'

  withdraw "$old"
  printf 'cask "forager" do\nend\n' > "$cask"
  if check "$cask" "$releases" "$list" 2> /dev/null; then fail 'a cask without a version line should fail'; fi
  echo 'check-tap-version self-test passed.'
)

case ${1:-} in
  --self-test) [[ $# -eq 1 ]] || exit 2; self_test ;;
  '' | -*) echo "Usage: $0 <cask file> <releases file> <withdrawal list> [grace hours] | --self-test" >&2; exit 2 ;;
  *) [[ $# -eq 3 || $# -eq 4 ]] || { echo "Usage: $0 <cask file> <releases file> <withdrawal list> [grace hours] | --self-test" >&2; exit 2; }
    check "$@" ;;
esac
