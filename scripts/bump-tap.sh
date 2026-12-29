#!/usr/bin/env bash
# Propose a new release to the hivecommons Homebrew tap: pin Casks/forager.rb
# to the tag and its bundles' checksums, and push that as branch forager-<tag>.
# The tap's forager-bump.yml workflow opens the pull request: a deploy key can
# push a branch but cannot use the GitHub API.
#   scripts/bump-tap.sh <tag> <directory with the bundles' .sha256 files>
#   scripts/bump-tap.sh --self-test
# TAP_DEPLOY_KEY holds the private half of a write deploy key on the tap.
# Changes nothing when the cask already pins the tag, when the branch is
# already pushed, or for a pre-release tag once the cask pins a final release.
set -euo pipefail

tap_repo=hivecommons/homebrew-hive
tap_remote=${TAP_REMOTE:-https://github.com/$tap_repo.git}
tap_push_remote=${TAP_PUSH_REMOTE:-git@github.com:$tap_repo.git}
cask=Casks/forager.rb
# github.com's published Ed25519 host key, so that the push never trusts a
# host key on first use:
# https://docs.github.com/en/authentication/keeping-your-account-and-data-secure/githubs-ssh-key-fingerprints
github_host_key='github.com ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl'
bot_name='github-actions[bot]'
bot_email='41898282+github-actions[bot]@users.noreply.github.com'

checksum() { # checksum <file.sha256>
  local sum
  sum=$(cut -d ' ' -f 1 "$1") || return 1
  [[ $sum =~ ^[0-9a-f]{64}$ ]] || { echo "$1 holds no SHA-256 checksum." >&2; return 1; }
  echo "$sum"
}

bump() (
  tag=$1 sums=$2
  if [[ ! $tag =~ ^v[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$ ]]; then
    echo "Tag '$tag' is not vX.Y.Z or vX.Y.Z-suffix." >&2
    exit 1
  fi
  version=${tag#v}
  branch=forager-$tag
  x86_64=$(checksum "$sums/Forager-x86_64.flatpak.sha256") || exit 1
  aarch64=$(checksum "$sums/Forager-aarch64.flatpak.sha256") || exit 1

  work=$(mktemp -d)
  trap 'rm -rf "$work"' EXIT
  git clone --quiet "$tap_remote" "$work/tap"
  cd "$work/tap"
  pinned=$(sed -nE 's/^  version "([^"]+)"$/\1/p' "$cask")
  [[ -n $pinned ]] || { echo "$cask has no version line." >&2; exit 1; }
  if [[ $pinned == "$version" ]]; then
    echo "The tap already pins $tag."
    exit 0
  fi
  if [[ $version == *-* && $pinned != *-* ]]; then
    echo "The tap pins the final release v$pinned, so the pre-release $tag is not proposed."
    exit 0
  fi
  if git rev-parse --verify --quiet "refs/remotes/origin/$branch" > /dev/null; then
    echo "The tap already has the branch $branch."
    exit 0
  fi

  git checkout --quiet -b "$branch"
  # Through a file, not sed -i, whose arguments differ between GNU and BSD.
  sed -E -e "s/^(  version )\"[^\"]*\"/\1\"$version\"/" \
    -e "s/(arm64_linux: +)\"[^\"]*\"/\1\"$aarch64\"/" \
    -e "s/(x86_64_linux: +)\"[^\"]*\"/\1\"$x86_64\"/" "$cask" > "$work/cask.rb"
  cat "$work/cask.rb" > "$cask"
  for value in "$version" "$aarch64" "$x86_64"; do
    grep -qF "\"$value\"" "$cask" || { echo "$cask was not changed to $value." >&2; exit 1; }
  done
  git -c user.name="$bot_name" -c user.email="$bot_email" commit --quiet --signoff \
    -m "forager $version" -m "Pin $cask to the Flatpak bundles of $tag." -- "$cask"

  # The key goes to a file only this user can read, removed on exit, and never
  # into an argument.
  (umask 077 && printf '%s\n' "${TAP_DEPLOY_KEY:?the private deploy key of the tap}" > "$work/key")
  printf '%s\n' "$github_host_key" > "$work/known_hosts"
  GIT_SSH_COMMAND="ssh -i $work/key -o IdentitiesOnly=yes -o StrictHostKeyChecking=yes -o UserKnownHostsFile=$work/known_hosts" \
    git push --quiet "$tap_push_remote" "HEAD:refs/heads/$branch"
  echo "Pushed $branch to the tap; its forager-bump.yml workflow opens the pull request."
)

self_test() (
  work=$(mktemp -d)
  trap 'rm -rf "$work"' EXIT
  fail() { echo "self-test: $1" >&2; exit 1; }
  git init --quiet --bare --initial-branch=main "$work/tap.git"
  git clone --quiet "$work/tap.git" "$work/seed" 2> /dev/null
  mkdir -p "$work/seed/Casks" "$work/sums"
  pin() { # pin <version>: what the tap's main has
    printf 'cask "forager" do\n  version "%s"\n  sha256 arm64_linux:  "old-arm",\n         x86_64_linux: "old-x86"\nend\n' \
      "$1" > "$work/seed/$cask"
    git -C "$work/seed" add "$cask"
    git -C "$work/seed" -c user.name=t -c user.email=t@example.com commit --quiet -m "pin $1"
    git -C "$work/seed" push --quiet origin HEAD:main
  }
  branches() { git -C "$work/tap.git" for-each-ref --format='%(refname:short)' refs/heads/forager-*; }
  tap_remote=$work/tap.git tap_push_remote=$work/tap.git TAP_DEPLOY_KEY=unused
  arm=$(printf 'a%.0s' {1..64}) x86=$(printf 'b%.0s' {1..64})
  echo "$arm  Forager-aarch64.flatpak" > "$work/sums/Forager-aarch64.flatpak.sha256"
  echo "$x86  Forager-x86_64.flatpak" > "$work/sums/Forager-x86_64.flatpak.sha256"

  pin 0.1.0-rc1
  bump v0.1.0-rc1 "$work/sums" > /dev/null
  [[ -z $(branches) ]] || fail 'the pinned tag should push nothing'
  bump v0.1.0-rc2 "$work/sums" > /dev/null
  got=$(git -C "$work/tap.git" show "forager-v0.1.0-rc2:$cask")
  want=$(printf 'cask "forager" do\n  version "0.1.0-rc2"\n  sha256 arm64_linux:  "%s",\n         x86_64_linux: "%s"\nend' "$arm" "$x86")
  [[ $got == "$want" ]] || fail "the bumped cask is wrong: $got"
  [[ $(git -C "$work/tap.git" diff --name-only main forager-v0.1.0-rc2) == "$cask" ]] || fail 'only the cask should change'
  before=$(git -C "$work/tap.git" rev-parse forager-v0.1.0-rc2)
  bump v0.1.0-rc2 "$work/sums" > /dev/null
  [[ $(git -C "$work/tap.git" rev-parse forager-v0.1.0-rc2) == "$before" ]] || fail 'a second run should keep the branch'

  pin 0.1.0
  bump v0.2.0-rc1 "$work/sums" > /dev/null
  [[ $(branches) == forager-v0.1.0-rc2 ]] || fail 'a pre-release should not follow a final release'
  bump v0.2.0 "$work/sums" > /dev/null
  branches | grep -qx forager-v0.2.0 || fail 'a final release should be proposed'

  if bump 0.3.0 "$work/sums" 2> /dev/null; then fail 'a tag without v should fail'; fi
  echo 'not a checksum' > "$work/sums/Forager-x86_64.flatpak.sha256"
  if bump v0.3.0 "$work/sums" 2> /dev/null; then fail 'a bad checksum file should fail'; fi
  echo 'bump-tap self-test passed.'
)

case ${1:-} in
  --self-test) [[ $# -eq 1 ]] || exit 2; self_test ;;
  '' | -*) echo "Usage: $0 <tag> <directory> | --self-test" >&2; exit 2 ;;
  *) [[ $# -eq 2 ]] || exit 2; bump "$1" "$(cd -- "$2" && pwd)" ;;
esac
