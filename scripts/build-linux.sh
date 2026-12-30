#!/usr/bin/env bash
set -euo pipefail

mode=${1:-}
if [[ $# -gt 1 || ( $# -eq 1 && $mode != --test && $mode != --coverage && $mode != --flatpak && $mode != --web ) ]]; then
  echo "Usage: $0 [--test|--coverage|--flatpak|--web]" >&2
  exit 2
fi

root=$(cd -- "$(dirname -- "$0")/.." && pwd)

# This runs here because Git in the container may not be able to list the
# tracked files. It only warns until the first release after it was added is
# out; remove --warn then, so that it fails the build.
if [[ $mode == --test || $mode == --coverage ]]; then
  "$root/scripts/check-file-size.sh" --self-test
  "$root/scripts/check-file-size.sh" --warn "$root"
fi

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

# The commit this checkout is at goes into the program, which shows it in
# Preferences and in Feedback reports. It is read here because Git in the
# container may not be able to. A source archive has none.
if commit=$(git -C "$root" rev-parse --verify --quiet HEAD) &&
    [[ $(git -C "$root" rev-parse --show-toplevel) -ef $root ]]; then
  commit_time=$(git -C "$root" log -1 --format=%ct)
  git -C "$root" diff --quiet HEAD -- || commit+=-modified
  run_args+=(--env "FORAGER_COMMIT=$commit" --env "FORAGER_COMMIT_TIME=$commit_time")
fi

# The end-to-end check of hive's signed release assets (the test in
# crates/forager-core/src/hive/hivectl/download.rs) reads GitHub, so it skips
# itself unless CI asks for it with FORAGER_E2E_HIVECTL=1; it then runs as
# part of the single workspace test invocation below, with no extra compile.
if [[ ${FORAGER_E2E_HIVECTL:-} == 1 ]]; then
  run_args+=(--env FORAGER_E2E_HIVECTL=1)
fi

build_args=()
if [[ $mode == --coverage ]]; then
  build_args+=(--build-arg INSTALL_COVERAGE=true)
fi
image=$("$engine" build --quiet "${build_args[@]}" --file "$root/ci/Containerfile" "$root/ci")
"$engine" run --rm "${run_args[@]}" --user "$build_user" \
  --cap-drop=ALL --security-opt=no-new-privileges \
  --env HOME=/tmp --env CARGO_HOME=/tmp/cargo --env FORAGER_GITHUB_CLIENT_ID \
  --volume "$root:/workspace:Z" --workdir /workspace "$image" \
  bash -euo pipefail -c '
  npm ci --no-audit --no-fund
  npm run build
  mode=${1:-}
  if [[ $mode == --web ]]; then
    # Forager in the browser as one program file, named as scripts/install.sh
    # fetches it, with its checksum.
    cargo build --locked --release -p forager-web --features embed-ui
    out=target/web-release
    file=forager-web-$(uname -m)
    rm -rf "$out" && mkdir -p "$out"
    strip -o "$out/$file" target/release/forager-web
    chmod 755 "$out/$file"
    # It must run on any normal Linux system, so it may use the C library and
    # the compiler support library, and nothing else.
    needed=$(readelf --dynamic "$out/$file" | sed -n "s/.*(NEEDED).*\[\(.*\)\].*/\1/p")
    if other=$(grep -Ev "^(libc|libm|libgcc_s|ld-linux-.*)\.so\.[0-9]+$" <<< "$needed"); then
      echo "The program needs libraries that a system may not have: $other" >&2
      exit 1
    fi
    (cd "$out" && sha256sum "$file" > "$file.sha256")
    exit 0
  fi
  cargo build --locked --release -p forager --features custom-protocol
  if [[ $mode == --test || $mode == --coverage ]]; then
    # Keep every test log so the credential scan can read it afterwards.
    logs=target/test-logs
    rm -rf "$logs" && mkdir -p "$logs"
    if [[ $mode == --coverage ]]; then
      cargo llvm-cov --locked --release --workspace --features forager/custom-protocol \
        --remap-path-prefix --lcov --output-path target/lcov.info 2>&1 | tee "$logs/cargo-test.log"
    else
      cargo test --locked --release --workspace --features forager/custom-protocol 2>&1 | tee "$logs/cargo-test.log"
    fi
    npm test 2>&1 | tee "$logs/npm-test.log"
    FORAGER_TEST_LOGS=$logs ./scripts/launch-test.sh 2>&1 | tee "$logs/launch-test.log"
    ./scripts/credential-scan.sh --self-test
    ./scripts/credential-scan.sh "$logs"
  fi
' -- "$@"

if [[ $mode == --flatpak ]]; then
    flatpak_args=()
    if [[ $engine == docker && $build_user != 0:0 ]]; then
      # Docker, unlike Podman's keep-id, adds no /etc/passwd entry for the
      # build UID, and dbus-daemon refuses to start without one.
      passwd_file=$(mktemp)
      trap 'rm -f "$passwd_file"' EXIT
      "$engine" run --rm --entrypoint cat "$image" /etc/passwd > "$passwd_file"
      echo "builder:x:${build_user%%:*}:${build_user##*:}:Forager build:/tmp:/bin/bash" >> "$passwd_file"
      flatpak_args+=(--volume "$passwd_file:/etc/passwd:ro")
    fi
    # Flatpak-builder uses bubblewrap to create nested sandboxes. Only the
    # packaging invocation needs this access (on CI, a disposable runner).
    "$engine" run --rm "${run_args[@]}" "${flatpak_args[@]}" --user "$build_user" \
      --privileged --env HOME=/tmp \
      --volume "$root:/workspace:Z" --workdir /workspace "$image" \
      dbus-run-session -- ./scripts/package-flatpak.sh
fi
