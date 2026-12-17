#!/usr/bin/env bash
set -euo pipefail

if [[ $# -gt 1 || ( $# -eq 1 && $1 != --test ) ]]; then
  echo "Usage: $0 [--test]" >&2
  exit 2
fi

root=$(cd -- "$(dirname -- "$0")/.." && pwd)
engine=${CONTAINER_ENGINE:-}
if [[ -z $engine ]]; then
  if command -v podman >/dev/null; then
    engine=podman
  else
    engine=docker
  fi
fi
if ! command -v "$engine" >/dev/null; then
  echo 'Install Podman or Docker to build Forager.' >&2
  exit 1
fi

run_args=()
build_user="$(id -u):$(id -g)"
case "$engine" in
  podman) run_args+=(--userns=keep-id) ;;
  docker)
    security_options=$(docker info --format '{{range .SecurityOptions}}{{println .}}{{end}}')
    if grep -qx 'name=rootless' <<< "$security_options"; then
      # Container UID/GID 0 maps to the rootless daemon's host user.
      build_user=0:0
    fi
    ;;
  *) echo 'CONTAINER_ENGINE must be podman or docker.' >&2; exit 2 ;;
esac

image=$("$engine" build --quiet --file "$root/ci/Containerfile" "$root/ci")
"$engine" run --rm "${run_args[@]}" --user "$build_user" \
  --cap-drop=ALL --security-opt=no-new-privileges \
  --env HOME=/tmp --env CARGO_HOME=/tmp/cargo --env FORAGER_GITHUB_CLIENT_ID \
  --volume "$root:/workspace:Z" --workdir /workspace "$image" \
  bash -euc '
    npm ci --no-audit --no-fund
    npm run build
    cargo build --locked --release -p forager --features custom-protocol
    if [[ ${1:-} == --test ]]; then
      cargo test --locked --release --workspace --features forager/custom-protocol
      npm test
      ./scripts/launch-test.sh
    fi
  ' -- "$@"
