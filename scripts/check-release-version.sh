#!/usr/bin/env bash
# Check that a release tag matches the version Forager reports, and that the
# metainfo's screenshot link names a tag whose tree contains the image.
#   scripts/check-release-version.sh <tag> [root]   tag is vX.Y.Z or vX.Y.Z-suffix
#   scripts/check-release-version.sh --self-test
# The screenshot link may name the tag being checked (then [root] must contain
# the image) or an earlier tag of the git repository at [root] whose tree
# contains it.
# Exit status: 0 when the tag matches all three files and the screenshot link
# resolves, 1 when it does not, 2 on usage errors.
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
  check_screenshot "$tag" "$root" || status=1
  return "$status"
}

screenshot_path=flatpak/screenshots/simple-view.png

check_screenshot() {
  local tag=$1 root=$2 url link
  url=$(sed -n 's#.*<image>\(.*\)</image>.*#\1#p' \
    "$root/flatpak/io.github.hivecommons.Forager.metainfo.xml" | head -n 1)
  local prefix=https://raw.githubusercontent.com/hivecommons/forager/
  if [[ $url != "$prefix"*"/$screenshot_path" ]]; then
    echo "The metainfo screenshot link '$url' is not $prefix<tag>/$screenshot_path." >&2
    return 1
  fi
  link=${url#"$prefix"}
  link=${link%"/$screenshot_path"}
  if [[ $link == "$tag" ]]; then
    if [[ ! -f $root/$screenshot_path ]]; then
      echo "The metainfo screenshot link names $tag, but this tree has no $screenshot_path." >&2
      return 1
    fi
    return 0
  fi
  if ! git -C "$root" rev-parse -q --verify "refs/tags/$link" > /dev/null 2>&1; then
    echo "The metainfo screenshot link names tag '$link', which does not exist." >&2
    return 1
  fi
  if ! git -C "$root" cat-file -e "refs/tags/$link:$screenshot_path" 2> /dev/null; then
    echo "The metainfo screenshot link names tag '$link', whose tree has no $screenshot_path." >&2
    return 1
  fi
}

self_test() (
  local work
  work=$(mktemp -d)
  trap 'rm -rf "$work"' EXIT
  mkdir -p "$work/flatpak"
  printf '[workspace]\n\n[workspace.package]\nversion = "0.1.0"\n\n[profile.release]\n' > "$work/Cargo.toml"
  printf '{\n  "name": "forager",\n  "version": "0.1.0",\n  "private": true\n}\n' > "$work/package.json"
  local meta_file=$work/flatpak/io.github.hivecommons.Forager.metainfo.xml
  local url=https://raw.githubusercontent.com/hivecommons/forager
  write_meta() {
    printf '<screenshots>\n  <image>%s/%s/%s</image>\n</screenshots>\n' "$url" "$1" "$screenshot_path" > "$meta_file"
    printf '<releases>\n  <release version="0.1.0" date="2026-12-16"/>\n  <release version="0.0.9"/>\n</releases>\n' \
      >> "$meta_file"
  }
  commit() { git -C "$work" -c user.name=test -c user.email=test@example.invalid -c commit.gpgsign=false commit -q "$@"; }
  mkdir -p "$work/flatpak/screenshots"
  printf 'png' > "$work/$screenshot_path"
  # The screenshot link names v0.1.0-rc1, the tag that first carries the image.
  git -C "$work" init -q
  git -C "$work" add "$screenshot_path"
  commit -m image
  git -C "$work" tag v0.1.0-rc1
  write_meta v0.1.0-rc1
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
  write_meta v0.1.0-rc1
  check v0.1.0 "$work" || { echo 'self-test: a link to a tag carrying the image should pass' >&2; return 1; }
  rm "$work/$screenshot_path"
  check v0.1.0 "$work" || { echo 'self-test: an earlier tag needs no image in this tree' >&2; return 1; }
  # The link may name the tag being checked only when this tree has the image.
  write_meta v0.1.0
  if check v0.1.0 "$work" 2> /dev/null; then echo 'self-test: a missing screenshot should fail' >&2; return 1; fi
  printf 'png' > "$work/$screenshot_path"
  check v0.1.0 "$work" || { echo 'self-test: a link to the checked tag should pass' >&2; return 1; }
  # A link to another tag needs that tag to exist and to carry the image.
  if check v0.1.0-test.1 "$work" 2> /dev/null; then echo 'self-test: a link to a missing tag should fail' >&2; return 1; fi
  commit --allow-empty -m empty
  git -C "$work" tag v0.1.0
  git -C "$work" rm -q "$screenshot_path"
  commit -m 'drop image'
  git -C "$work" tag -f v0.1.0 > /dev/null
  if check v0.1.0-test.1 "$work" 2> /dev/null; then echo 'self-test: a tag without the image should fail' >&2; return 1; fi
  write_meta 'v0.1.0-rc1/../v0.1.0'
  if check v0.1.0 "$work" 2> /dev/null; then echo 'self-test: a malformed link should fail' >&2; return 1; fi
  echo 'check-release-version self-test passed.'
)

case ${1:-} in
  --self-test) [[ $# -eq 1 ]] || exit 2; self_test ;;
  '' | -*) echo "Usage: $0 <tag> [root] | --self-test" >&2; exit 2 ;;
  *) [[ $# -le 2 ]] || exit 2; check "$@" ;;
esac
