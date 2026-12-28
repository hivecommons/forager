#!/usr/bin/env bash
# Line-count ratchet for the tracked .rs and .ts files.
#
# Usage:
#   scripts/check-file-size.sh [--warn] [root]
#   scripts/check-file-size.sh --self-test
#
# - A file listed in scripts/file-size-baseline.txt fails when it has more
#   lines than its entry there.
# - Any other file fails when it has more than 800 lines.
# A file that shrank, or is gone, passes: the check then prints how to change
# its entry, so that the split and the lower entry land together.
#
# Only non-test lines count, so adding tests never fails the check:
# - Test files are left out: anything under a tests/ directory, tests.rs,
#   *_tests.rs, *.test.ts and *.spec.ts.
# - So is an inline `#[cfg(test)] mod name { ... }`, wherever in the file it
#   is. It ends at the first line that is only a `}`, with or without a `;` or
#   a `//` comment after it, at the indentation of the `mod`, which is where
#   rustfmt puts it. Such a line inside a multi-line string ends it early, which
#   counts too many lines, never too few.
#
# --warn reports files that are too long without failing.
#
# Exit status: 0 when no file is too long (or with --warn), 1 when one is,
# 2 on usage errors, a malformed baseline or a failure to read the files.
set -euo pipefail

limit=800
baseline=scripts/file-size-baseline.txt

# Print "<non-test lines> <path>" for each of the given files.
count_lines() {
  awk '
    FNR == 1 { rust = FILENAME ~ /\.rs$/; in_tests = 0; held = 0 }
    { lines[FILENAME] += 0 }
    in_tests {
      if (index($0, indent "}") == 1 &&
          substr($0, length(indent) + 2) ~ /^[ \t]*;?[ \t]*(\/\/.*)?$/) in_tests = 0
      next
    }
    # Hold back a #[cfg(test)] and the attributes after it until the line
    # that shows whether they belong to an inline module.
    rust && !held && /^[ \t]*#\[cfg\(test\)\][ \t]*$/ {
      held = 1
      lines[FILENAME]++
      next
    }
    held && /^[ \t]*#\[.*\][ \t]*$/ { held++; lines[FILENAME]++; next }
    held && /^[ \t]*(pub(\([^)]*\))?[ \t]+)?mod[ \t]+[A-Za-z0-9_]+[ \t]*\{[ \t]*$/ {
      lines[FILENAME] -= held
      held = 0
      in_tests = 1
      match($0, /^[ \t]*/)
      indent = substr($0, 1, RLENGTH)
      next
    }
    { held = 0; lines[FILENAME]++ }
    END { for (file in lines) print lines[file], file }
  ' "$@"
}

# Print the message $3 about the file $2, as a GitHub annotation of level $1
# on CI so that it shows on the pull request.
report() {
  if [[ ${GITHUB_ACTIONS:-} == true ]]; then
    echo "::$1 file=$2::$3"
  else
    echo "file-size: $1: $3"
  fi
}

check() {
  local level=error
  if [[ $1 == --warn ]]; then
    level=warning
    shift
  fi
  cd -- "$1" || return 2
  if ! [[ $(git rev-parse --show-toplevel 2> /dev/null) -ef . ]]; then
    echo 'file-size: not a Git checkout, so there are no tracked files to check; skipping.'
    return 0
  fi

  local -A allowed=() counted=()
  local lines path extra line number=0
  if [[ ! -r $baseline ]]; then
    echo "file-size: cannot read $baseline." >&2
    return 2
  fi
  while IFS= read -r line || [[ -n $line ]]; do
    number=$((number + 1))
    [[ $line =~ ^[[:space:]]*(#|$) ]] && continue
    read -r lines path extra <<< "$line"
    if [[ ! $lines =~ ^[1-9][0-9]*$ || -z $path || -n $extra || -n ${allowed[$path]:-} ]]; then
      echo "file-size: $baseline:$number: expected one \"<lines> <path>\" entry per file: $line" >&2
      return 2
    fi
    allowed[$path]=$lines
  done < "$baseline"

  local tracked counts files=()
  tracked=$(git -c core.quotePath=false ls-files -- '*.rs' '*.ts') || return 2
  while IFS= read -r path; do
    case "/$path" in
      */tests/* | */tests.rs | *_tests.rs | *.test.ts | *.spec.ts) continue ;;
    esac
    # A file deleted but not yet committed is still tracked.
    [[ -f $path ]] && files+=("$path")
  done <<< "$tracked"
  if (( ${#files[@]} > 0 )); then
    counts=$(count_lines "${files[@]}" | LC_ALL=C sort -k 2) || return 2
    while read -r lines path; do
      counted[$path]=$lines
    done <<< "$counts"
  fi

  local too_long=0 base
  for path in "${files[@]}"; do
    lines=${counted[$path]:-0}
    base=${allowed[$path]:-}
    if [[ -z $base ]]; then
      if (( lines > limit )); then
        report "$level" "$path" "$path has $lines non-test lines, over the limit of $limit. Split it instead of adding it to $baseline."
        too_long=$((too_long + 1))
      fi
    elif (( lines > base )); then
      report "$level" "$path" "$path has $lines non-test lines, over the $base in $baseline. Move code out of it instead of raising the entry."
      too_long=$((too_long + 1))
    elif (( lines <= limit )); then
      report notice "$path" "$path is down to $lines non-test lines. Remove its entry from $baseline."
    elif (( lines < base )); then
      report notice "$path" "$path is down to $lines non-test lines. Lower its entry in $baseline from $base to $lines."
    fi
  done
  for path in "${!allowed[@]}"; do
    [[ -f $path ]] || report notice "$baseline" "$path is gone. Remove its entry from $baseline."
  done

  if (( too_long == 0 )); then
    echo "file-size: ${#files[@]} file(s) checked, none too long."
  elif [[ $level == warning ]]; then
    echo "file-size: $too_long file(s) too long. This is only a warning for now."
  else
    echo "file-size: $too_long file(s) too long." >&2
    return 1
  fi
}

# Build a small repository and require the check to tell its files apart.
self_test() {
  # The check skips a tree without Git, so do not fail a host that has none.
  if ! command -v git > /dev/null; then
    echo 'file-size self-test: Git is not installed; skipping.'
    return 0
  fi
  local work
  work=$(mktemp -d)
  # shellcheck disable=SC2064 # $work is local, so expand it now.
  trap "rm -rf '$work'" EXIT
  git init --quiet "$work"
  mkdir -p "$work/scripts" "$work/src/tests"

  # Print $1 lines of code. `head` closes the pipe early, which fails `yes`.
  code() { yes 'let x = 1;' | head -n "$1" || true; }
  # Run the check with the options $3... and require exit status $1 and, in
  # its output, the text $2.
  expect() {
    local want=$1 text=$2 status=0 output
    shift 2
    git -C "$work" add --all
    output=$(GITHUB_ACTIONS='' check "$@" "$work" 2>&1) || status=$?
    if (( status != want )) || [[ $output != *"$text"* ]]; then
      echo "file-size self-test: expected exit $want and \"$text\", got exit $status and:" >&2
      echo "$output" >&2
      exit 1
    fi
  }

  # A listed file with test modules in the middle and at the end: 900 lines
  # count, among them the attribute and the `mod` of a test module that is in
  # a file of its own.
  {
    code 398
    printf '#[cfg(test)]\nmod elsewhere;\n'
    printf '#[cfg(test)]\n#[allow(dead_code)]\npub(super) mod middle {\n    fn f() {\n    }\n'
    code 700
    printf '} // mod middle\n'
    code 400
    printf '#[cfg(test)]\nmod closed_with_semicolon {\n'
    code 700
    printf '};\n'
    code 100
    printf '#[cfg(test)]\nmod tests {\n'
    code 700
    printf '}\n'
  } > "$work/src/listed.rs"
  printf '# A comment.\n\n900 src/listed.rs\n' > "$work/$baseline"
  code 800 > "$work/src/at_limit.ts"
  local name
  for name in tests/big.rs tests.rs some_tests.rs big.test.ts big.spec.ts; do
    code 900 > "$work/src/$name"
  done
  expect 0 '2 file(s) checked, none too long.'

  code 1 >> "$work/src/listed.rs"
  expect 1 'src/listed.rs has 901 non-test lines, over the 900 in'
  expect 0 'src/listed.rs has 901 non-test lines, over the 900 in' --warn

  code 850 > "$work/src/listed.rs"
  expect 0 'Lower its entry in scripts/file-size-baseline.txt from 900 to 850.'
  code 800 > "$work/src/listed.rs"
  expect 0 'src/listed.rs is down to 800 non-test lines. Remove its entry'
  rm "$work/src/listed.rs"
  expect 0 'src/listed.rs is gone.'

  code 801 > "$work/src/at_limit.ts"
  expect 1 'src/at_limit.ts has 801 non-test lines, over the limit of 800.'

  echo '900 src/a.rs src/b.rs' > "$work/$baseline"
  expect 2 'scripts/file-size-baseline.txt:1: expected one' --warn
  printf '900 src/a.rs\n901 src/a.rs\n' > "$work/$baseline"
  expect 2 'scripts/file-size-baseline.txt:2: expected one' --warn
  rm "$work/$baseline"
  expect 2 'cannot read scripts/file-size-baseline.txt' --warn
  rm -r "$work/scripts"
  local status=0
  (check "$work/scripts") > /dev/null 2>&1 || status=$?
  if (( status != 2 )); then
    echo "file-size self-test: expected exit 2 for a missing root, got $status" >&2
    exit 1
  fi
  echo 'file-size self-test passed.'
}

usage() {
  echo "Usage: $0 [--warn] [root] | --self-test" >&2
  exit 2
}

if [[ ${1:-} == --self-test ]]; then
  (( $# == 1 )) || usage
  self_test
  exit
fi
options=()
if [[ ${1:-} == --warn ]]; then
  options+=(--warn)
  shift
fi
[[ $# -le 1 && ${1:-} != -* ]] || usage
check "${options[@]}" "${1:-$(dirname -- "$0")/..}"
