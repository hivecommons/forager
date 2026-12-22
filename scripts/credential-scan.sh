#!/usr/bin/env bash
# Scan test logs, diagnostics and interface snapshots for credentials.
#
# Usage:
#   scripts/credential-scan.sh <path>...   scan files and directories
#   scripts/credential-scan.sh --self-test  plant a token and require a failure
#
# Exit status: 0 when nothing looks like a credential, 1 when something does,
# 2 on usage errors, when none of the given paths exists, or when a file
# could not be read. Files are read as text, also when they hold a NUL byte,
# and terminal colour codes are removed before matching. Findings are
# reported by file, line and pattern; the matched text itself is masked so
# the scan never repeats a leak into the CI log.
set -euo pipefail

usage() {
  echo "Usage: $0 <path>... | --self-test" >&2
  exit 2
}

# One extended regular expression per credential shape. GitHub tokens are a
# prefix at a word boundary followed by at least 36 token characters, the
# same rule forager-core applies to hivectl output; a bare mention of the
# word "token" or a name such as `laughs_hive` never matches.
pattern_names=(
  github-token
  github-fine-grained-token
  anthropic-api-key
  openai-api-key
  private-key-block
  bearer-authorization
  json-web-token
)
pattern_regexes=(
  '(^|[^A-Za-z0-9_])gh[opsur]_[A-Za-z0-9]{36,}'
  '(^|[^A-Za-z0-9_])github_pat_[A-Za-z0-9_]{36,}'
  '(^|[^A-Za-z0-9_])sk-ant-[A-Za-z0-9_-]{20,}'
  '(^|[^A-Za-z0-9_])sk-proj-[A-Za-z0-9_-]{20,}'
  '-----BEGIN [A-Z ]*PRIVATE KEY-----'
  '[Aa]uthorization: *[Bb]earer +[A-Za-z0-9._~+/=-]{20,}'
  'eyJ[A-Za-z0-9_-]{8,}\.eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}'
)

# Directories that are never test output.
exclude_dirs=(.git node_modules release debug)

# Show enough of a match to recognise its shape and nothing more.
mask() {
  local text=$1
  if (( ${#text} > 12 )); then
    printf '%s…(%d chars)' "${text:0:8}" "${#text}"
  else
    printf '%s' "$text"
  fi
}

scan() {
  local findings=0 scanned=0 errors=0 path i file status
  # The escape character that starts a terminal colour code.
  local esc=$'\033'
  # -a reads every file as text, so a NUL byte does not make grep skip it.
  local list_args=(-r -a -l -Z -e '')
  for i in "${exclude_dirs[@]}"; do
    list_args+=("--exclude-dir=$i")
  done
  local tmp
  tmp=$(mktemp -d)
  for path in "$@"; do
    if [[ ! -e $path ]]; then
      echo "credential-scan: $path does not exist; skipping." >&2
      continue
    fi
    scanned=$((scanned + 1))
    # List the files to scan. grep exits 1 when it lists none, which is
    # fine; 2 or more means something could not be read.
    status=0
    grep "${list_args[@]}" -- "$path" > "$tmp/files" || status=$?
    if (( status > 1 )); then
      echo "credential-scan: could not read everything under $path (grep exit $status)." >&2
      errors=$((errors + 1))
    fi
    while IFS= read -r -d '' file; do
      # Remove colour codes before matching: one directly before a token
      # ends in a letter, which would hide the token's word boundary.
      status=0
      sed "s/$esc\[[0-9;]*m//g" -- "$file" > "$tmp/text" || status=$?
      if (( status != 0 )); then
        echo "credential-scan: could not read $file (sed exit $status)." >&2
        errors=$((errors + 1))
        continue
      fi
      for i in "${!pattern_regexes[@]}"; do
        local name=${pattern_names[$i]} regex=${pattern_regexes[$i]}
        # grep exits 1 on no match, which is the good outcome here; 2 or
        # more is an error and must not pass as "no match".
        local matches
        status=0
        matches=$(grep -a -E -n -o -H --label="$file" -e "$regex" < "$tmp/text") || status=$?
        if (( status > 1 )); then
          echo "credential-scan: grep failed on $file for $name (exit $status)." >&2
          errors=$((errors + 1))
          continue
        fi
        [[ -z $matches ]] && continue
        while IFS= read -r line; do
          local location=${line%%:*}
          local rest=${line#*:}
          local lineno=${rest%%:*}
          local text=${rest#*:}
          # Drop the boundary character the regex may have captured.
          text=${text# }
          echo "credential-scan: $location:$lineno: $name: $(mask "$text")" >&2
          findings=$((findings + 1))
        done <<< "$matches"
      done
    done < "$tmp/files"
  done
  rm -rf "$tmp"
  if (( scanned == 0 )); then
    echo 'credential-scan: nothing to scan.' >&2
    return 2
  fi
  if (( errors > 0 )); then
    echo "credential-scan: $errors error(s); the scan is not complete." >&2
  fi
  if (( findings > 0 )); then
    echo "credential-scan: $findings finding(s) look like credentials." >&2
    return 1
  fi
  if (( errors > 0 )); then
    return 2
  fi
  echo "credential-scan: $scanned path(s) clean."
}

# Plant a synthetic token and require the scan to fail on it, then require
# a clean log to pass. The token body is assembled at run time so this file
# never carries anything token-shaped itself.
self_test() {
  local work
  work=$(mktemp -d)
  trap 'rm -rf "$work"' RETURN
  mkdir "$work/planted" "$work/clean"
  local body
  body=$(printf 'A%.0s' {1..36})
  printf 'relay started with token ghp_%s for the fixture\n' "$body" > "$work/planted/relay.log"
  printf 'token expired; sign in again\nhive laughs_hive joined\n' > "$work/clean/status.log"

  local status=0
  scan "$work/planted" 2> /dev/null || status=$?
  if (( status != 1 )); then
    echo "credential-scan self-test: planted token was not found (exit $status)." >&2
    return 1
  fi
  if ! scan "$work/clean" > /dev/null; then
    echo 'credential-scan self-test: a clean log was reported as a leak.' >&2
    return 1
  fi
  # A token directly after a terminal colour code is still found.
  mkdir "$work/colour"
  printf 'token=\033[0mghp_%s\n' "$body" > "$work/colour/relay.log"
  status=0
  scan "$work/colour" > /dev/null 2>&1 || status=$?
  if (( status != 1 )); then
    echo "credential-scan self-test: a token after a colour code was not found (exit $status)." >&2
    return 1
  fi
  # A NUL byte in a log does not hide the rest of the file.
  mkdir "$work/nul"
  printf 'ghp_%s started\n\0\n' "$body" > "$work/nul/relay.log"
  status=0
  scan "$work/nul" > /dev/null 2>&1 || status=$?
  if (( status != 1 )); then
    echo "credential-scan self-test: a token in a file with a NUL byte was not found (exit $status)." >&2
    return 1
  fi
  # A single file named on the command line is reported by its path, and
  # its token is masked like any other.
  local report
  report=$(scan "$work/planted/relay.log" 2>&1) || true
  if [[ $report == *"$body"* || $report != *"$work/planted/relay.log:1: github-token: "* ]]; then
    echo 'credential-scan self-test: the report for a single file showed the token or left out the file name.' >&2
    return 1
  fi
  # A grep error is an error, not a clean result. An unusable pattern makes
  # grep exit with status 2; the subshell keeps it out of the real patterns.
  status=0
  (
    pattern_names+=(unusable-pattern)
    pattern_regexes+=('[')
    scan "$work/clean" > /dev/null 2>&1
  ) || status=$?
  if (( status != 2 )); then
    echo "credential-scan self-test: a grep error was not reported as an error (exit $status)." >&2
    return 1
  fi
  echo 'credential-scan self-test passed.'
}

(( $# > 0 )) || usage
if [[ $1 == --self-test ]]; then
  (( $# == 1 )) || usage
  self_test
else
  for arg in "$@"; do
    [[ $arg == --* ]] && usage
  done
  scan "$@"
fi
