#!/usr/bin/env bash
set -euo pipefail

mode=${1:-}
if [[ $# -gt 1 || ( $# -eq 1 && $mode != --test && $mode != --coverage && $mode != --web ) ]]; then
  echo "Usage: $0 [--test|--coverage|--web]" >&2
  exit 2
fi

root=$(cd -- "$(dirname -- "$0")/.." && pwd)

# This runs here because Git in the container may not be able to list the
# tracked files.
if [[ $mode == --test || $mode == --coverage ]]; then
  "$root/scripts/check-file-size.sh" --self-test
  "$root/scripts/check-file-size.sh" "$root"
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

# An optional host directory that keeps what the container run downloads
# and compiles: its `cargo-home` becomes the container's CARGO_HOME
# (/tmp/cargo) and its `target` the cargo target directory. CI restores a
# directory there before the run and keeps it afterwards, so the
# dependency tree is downloaded and compiled once per change to Cargo.lock
# or ci/Containerfile instead of on every run (#994). The directories are
# made here because the container engine would make a missing one itself,
# as a user the container then cannot write as.
if [[ -n ${FORAGER_CARGO_CACHE:-} ]]; then
  mkdir -p "$FORAGER_CARGO_CACHE/cargo-home" "$FORAGER_CARGO_CACHE/target"
  run_args+=(--volume "$FORAGER_CARGO_CACHE/cargo-home:/tmp/cargo:Z"
    --volume "$FORAGER_CARGO_CACHE/target:/cache-target:Z"
    --env CARGO_TARGET_DIR=/cache-target)
fi

build_args=()
if [[ $mode == --coverage ]]; then
  build_args+=(--build-arg INSTALL_COVERAGE=true)
fi
image=$("$engine" build --quiet "${build_args[@]}" --file "$root/ci/Containerfile" "$root/ci")
# shellcheck disable=SC2016
"$engine" run --rm "${run_args[@]}" --user "$build_user" \
  --cap-drop=ALL --security-opt=no-new-privileges \
  --env HOME=/tmp --env CARGO_HOME=/tmp/cargo --env FORAGER_GITHUB_CLIENT_ID \
  --volume "$root:/workspace:Z" --workdir /workspace "$image" \
  bash -euo pipefail -c '
  npm ci --no-audit --no-fund
  npm run build
  mode=${1:-}
  if [[ -z $mode || $mode == --web ]]; then
    # Forager in the browser as one program file, named as scripts/install.sh
    # fetches it, with its checksum.
    cargo build --locked --release -p forager-web --features embed-ui
    out=target/web-release
    file=forager-web-$(uname -m)
    rm -rf "$out" && mkdir -p "$out"
    strip -o "$out/$file" "${CARGO_TARGET_DIR:-target}/release/forager-web"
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
  if [[ $mode == --test || $mode == --coverage ]]; then
    # Keep every test log so the credential scan can read it afterwards.
    logs=target/test-logs
    rm -rf "$logs" && mkdir -p "$logs"
    if [[ $mode == --coverage ]]; then
      cargo llvm-cov --locked --release --workspace \
        --remap-path-prefix --lcov --output-path target/lcov.info 2>&1 | tee "$logs/cargo-test.log"
    else
      cargo test --locked --release --workspace 2>&1 | tee "$logs/cargo-test.log"
    fi
    npm test 2>&1 | tee "$logs/npm-test.log"
    ./scripts/credential-scan.sh --self-test
    ./scripts/credential-scan.sh "$logs"
    # A target directory that survives the run (CARGO_TARGET_DIR is set
    # only when one is mounted, #994) is kept to the dependency tree: the
    # crates of the workspace itself are rebuilt on every run, because the
    # commit they are built from changes, so their artifacts there would
    # only make the cache bigger. Coverage builds its copies into a target
    # directory of its own under the mounted one. The build and test
    # invocations above all say --release, so the clean has to name that
    # profile too: without it cargo clean removes only the dev profile
    # artifacts and the release ones stay in the cache.
    if [[ -n ${CARGO_TARGET_DIR:-} ]]; then
      # The names come on one line, space-separated, so read -a splits them
      # on that; mapfile would split on newlines and keep them all as one
      # word, which cargo clean --package then rejects.
      members=()
      read -r -a members < <(
        cargo metadata --locked --no-deps --format-version 1 |
          node -e "let all = \"\";
            process.stdin.on(\"data\", chunk => all += chunk).on(\"end\", () =>
              console.log(JSON.parse(all).packages.map(p => p.name).join(\" \")))"
      ) || true
      for member in "${members[@]}"; do
        cargo clean --release --package "$member"
        cargo clean --release --package "$member" --target-dir "$CARGO_TARGET_DIR/llvm-cov-target"
      done
    fi
  fi
' -- "$@"
