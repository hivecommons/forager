#!/usr/bin/env bash
# Render the Flathub manifest and its vendored dependency sources.
#
# Flathub builds applications from source with no network access during the
# build, so every Cargo and npm dependency must be listed as a manifest
# source. This script runs the two pinned generators from
# flatpak/flatpak-builder-tools over the lockfiles and writes a complete
# flatpak-builder input into target/flathub/:
#
#   io.github.hivecommons.Forager.json   the manifest, app source filled in
#   cargo-sources.json                   Cargo.lock as vendored sources
#   node-sources.json                    package-lock.json as cached sources
#   shared-modules/                      the vendored tray-icon modules
#   forager-src.tar.gz                   only with --from-checkout
#
#   scripts/update-flathub-manifest.sh --from-checkout
#       The app source is a tarball of the current HEAD. This is what CI
#       builds to prove the manifest compiles the app from source.
#   scripts/update-flathub-manifest.sh <tag>
#       The app source is the tagged commit, and the lockfiles are read from
#       that tag. The render is a reference for the hand-written submission
#       manifest and a build check, not the submission: Flathub's generative
#       AI policy forbids submitting it (see docs/flathub.md). The tag must
#       exist locally (git fetch --tags).
#   scripts/update-flathub-manifest.sh --self-test
#       Exercise the rendering against a scratch tree, without network.
#
# See docs/flathub.md for the submission and per-release update process.
set -euo pipefail

root=$(cd -- "$(dirname -- "$0")/.." && pwd)
cd "$root"

canonical=flatpak/flathub/io.github.hivecommons.Forager.json
packaged_manifest=flatpak/io.github.hivecommons.Forager.yml
app_id=io.github.hivecommons.Forager
repo_url=https://github.com/hivecommons/forager.git
out=target/flathub
# The generators are pinned to one commit of flatpak-builder-tools so every
# run of this script produces the same sources for the same lockfiles.
tools_commit=9d86d336a39b9af38b86f114b6ce5820fe260f91

die() {
    echo "update-flathub-manifest: $*" >&2
    exit 1
}

# Render the manifest from the canonical one: fill in the app
# source and check that the Flathub manifest keeps every host-reaching grant
# of the release manifest in docs/permissions.md.
#   render <from-checkout|tag> <tag or -> <commit or -> <canonical> <yml> <out>
render() {
    python3 - "$1" "$2" "$3" "$4" "$5" "$6" <<'PY'
import json
import sys

mode, tag, commit, canonical, packaged, output = sys.argv[1:7]

with open(canonical, encoding="utf-8") as f:
    manifest = json.load(f)

# The host-reaching grants of the release manifest: the same lines
# scripts/check-flatpak-permissions.sh holds docs/permissions.md to.
grants = []
in_args = False
with open(packaged, encoding="utf-8") as f:
    for line in f:
        stripped = line.strip()
        if not line[:1].isspace():
            in_args = stripped == "finish-args:"
            continue
        if in_args and stripped.startswith("- --"):
            grant = stripped[2:]
            if grant.startswith(
                ("--talk-name=", "--system-talk-name=", "--own-name=", "--system-own-name=", "--filesystem=")
            ):
                # Portals are reached without a bus-name grant, and Flathub's
                # linter rejects one (finish-args-portal-talk-name).
                if not grant.startswith("--talk-name=org.freedesktop.portal."):
                    grants.append(grant)

flathub_grants = [
    arg
    for arg in manifest.get("finish-args", [])
    if arg.startswith(
        ("--talk-name=", "--system-talk-name=", "--own-name=", "--system-own-name=", "--filesystem=")
    )
]
if set(grants) != set(flathub_grants):
    sys.exit(
        "the Flathub manifest and %s disagree on host-reaching grants:\n"
        "  only in the release manifest: %s\n"
        "  only in the Flathub manifest: %s\n"
        "Keep the two manifests' talk-name, own-name and filesystem grants identical; "
        "docs/permissions.md documents them."
        % (
            packaged,
            sorted(set(grants) - set(flathub_grants)),
            sorted(set(flathub_grants) - set(grants)),
        )
    )

modules = [m for m in manifest.get("modules", []) if isinstance(m, dict)]
sources = next(m["sources"] for m in modules if m.get("name") == "forager")
app_source = next(
    s
    for s in sources
    if isinstance(s, dict) and s.get("url") == "https://github.com/hivecommons/forager.git"
)
if mode == "from-checkout":
    sources[sources.index(app_source)] = {"type": "archive", "path": "forager-src.tar.gz"}
else:
    app_source["tag"] = tag
    app_source["commit"] = commit

with open(output, "w", encoding="utf-8") as f:
    json.dump(manifest, f, indent=2)
    f.write("\n")
PY
}

# Tar up HEAD the way a GitHub tag archive lays out: tracked files only,
# under a single forager/ directory.
#   make_source_tarball <git-dir> <tarball>
make_source_tarball() {
    local git_dir=$1 tarball=$2 work
    work=$(mktemp -d)
    mkdir "$work/forager"
    git -C "$git_dir" archive --format=tar HEAD | tar -x -C "$work/forager"
    tar -C "$work" -czf "$tarball" forager
    rm -rf "$work"
}

# Run the pinned generators over the given lockfiles and assemble target/flathub.
#   generate_sources <cargo-lock> <package-lock>
generate_sources() {
    local cargo_lock=$1 package_lock=$2 work
    work=$(mktemp -d)
    trap 'rm -rf "$work"' RETURN
    curl -fsSL "https://github.com/flatpak/flatpak-builder-tools/archive/$tools_commit.tar.gz" \
        | tar -xz -C "$work"
    python3 -m venv "$work/venv"
    "$work/venv/bin/pip" install --quiet 'aiohttp>=3.9,<4' 'PyYAML>=6,<7' 'tomlkit>=0.13,<1'
    mkdir -p "$out"
    "$work/venv/bin/python" "$work/flatpak-builder-tools-$tools_commit/cargo/flatpak-cargo-generator.py" \
        "$cargo_lock" -o "$out/cargo-sources.json"
    # The Playwright browsers are only used by the test suites, never by the
    # packaged app, so they stay out of the Flathub build.
    (cd "$work/flatpak-builder-tools-$tools_commit/node" &&
        "$work/venv/bin/python" -m flatpak_node_generator npm \
            --no-playwright-browsers "$package_lock" -o "$root/$out/node-sources.json")
    rm -rf "$out/shared-modules"
    cp -R flatpak/flathub/shared-modules "$out/shared-modules"
}

self_test() (
    work=$(mktemp -d)
    trap 'rm -rf "$work"' EXIT
    mkdir -p "$work/repo" "$work/flatpak"

    # A scratch repository whose HEAD becomes the source tarball.
    git -C "$work/repo" init -q
    git -C "$work/repo" -c user.name=selftest -c user.email=selftest@example.com \
        commit -q --allow-empty -m marker
    echo marker > "$work/repo/marker"
    git -C "$work/repo" add marker
    git -C "$work/repo" -c user.name=selftest -c user.email=selftest@example.com \
        commit -q -m file

    # A scratch canonical manifest with the same forager module shape.
    cat > "$work/flatpak/manifest.json" <<'EOF'
{
  "app-id": "io.github.hivecommons.Forager",
  "finish-args": [
    "--talk-name=org.freedesktop.Flatpak",
    "--filesystem=xdg-run/podman:ro"
  ],
  "modules": [
    {
      "name": "forager",
      "buildsystem": "simple",
      "sources": [
        {
          "type": "git",
          "url": "https://github.com/hivecommons/forager.git",
          "tag": "v0.1.0",
          "commit": "SET-BY-scripts/update-flathub-manifest.sh"
        },
        "cargo-sources.json"
      ]
    }
  ]
}
EOF
    cat > "$work/flatpak/packaged.yml" <<'EOF'
app-id: io.github.hivecommons.Forager
finish-args:
  - --talk-name=org.freedesktop.Flatpak
  - --filesystem=xdg-run/podman:ro
  - --share=network
EOF

    local out=$work/rendered.json
    render from-checkout - - "$work/flatpak/manifest.json" "$work/flatpak/packaged.yml" "$out"
    python3 -c '
import json, sys
manifest = json.load(open(sys.argv[1]))
source = manifest["modules"][0]["sources"][0]
assert source == {"type": "archive", "path": "forager-src.tar.gz"}, source
' "$out" || die "self-test: from-checkout should swap in the tarball source"
    make_source_tarball "$work/repo" "$work/forager-src.tar.gz"
    tar -tzf "$work/forager-src.tar.gz" | grep -qx 'forager/marker' ||
        die "self-test: the source tarball should carry the tracked files"

    render tag v9.9.9 f00dcafe "$work/flatpak/manifest.json" "$work/flatpak/packaged.yml" "$out"
    python3 -c '
import json, sys
source = json.load(open(sys.argv[1]))["modules"][0]["sources"][0]
assert source["tag"] == "v9.9.9" and source["commit"] == "f00dcafe", source
' "$out" || die "self-test: a tag render should pin the tag and commit"

    # A bus name the app owns reaches the host like one it talks to, so the
    # two manifests must agree on it. The cases work on copies of the two
    # fixtures, with the grant added after the first one.
    local own err
    for own in --own-name=org.example.Owned --system-own-name=org.example.Owned; do
        sed "/--talk-name=org.freedesktop.Flatpak/a\\    \"$own\"," \
            "$work/flatpak/manifest.json" > "$work/flatpak/manifest-own.json"
        sed "/--talk-name=org.freedesktop.Flatpak/a\\  - $own" \
            "$work/flatpak/packaged.yml" > "$work/flatpak/packaged-own.yml"
        # In both manifests: the render succeeds.
        render tag v9.9.9 f00dcafe "$work/flatpak/manifest-own.json" \
            "$work/flatpak/packaged-own.yml" "$out" ||
            die "self-test: $own in both manifests should render"
        # Only in the release manifest: the render fails and names the grant.
        if err=$(render tag v9.9.9 f00dcafe "$work/flatpak/manifest.json" \
            "$work/flatpak/packaged-own.yml" "$out" 2>&1); then
            die "self-test: $own missing from the Flathub manifest should fail"
        fi
        [[ $err == *"only in the release manifest: ['$own']"* ]] ||
            die "self-test: the message should name $own as only in the release manifest"
        # Only in the Flathub manifest: the render fails and names the grant.
        if err=$(render tag v9.9.9 f00dcafe "$work/flatpak/manifest-own.json" \
            "$work/flatpak/packaged.yml" "$out" 2>&1); then
            die "self-test: $own only in the Flathub manifest should fail"
        fi
        [[ $err == *"only in the Flathub manifest: ['$own']"* ]] ||
            die "self-test: the message should name $own as only in the Flathub manifest"
    done

    # A grant the Flathub manifest lacks must fail the render.
    sed -i '/--filesystem=xdg-run\/podman:ro/d' "$work/flatpak/manifest.json"
    if render tag v9.9.9 f00dcafe "$work/flatpak/manifest.json" "$work/flatpak/packaged.yml" "$out" \
        2> /dev/null; then
        die "self-test: a grant missing from the Flathub manifest should fail"
    fi
    echo "update-flathub-manifest self-test passed."
)

case ${1:-} in
    --self-test)
        [[ $# -eq 1 ]] || exit 2
        self_test
        ;;
    --from-checkout)
        [[ $# -eq 1 ]] || exit 2
        mkdir -p "$out"
        make_source_tarball "$root" "$out/forager-src.tar.gz"
        generate_sources "$root/Cargo.lock" "$root/package-lock.json"
        render from-checkout - - "$canonical" "$packaged_manifest" \
            "$out/$app_id.json"
        echo "Rendered $out/$app_id.json from HEAD; CI builds it with scripts/build-linux.sh --flathub."
        ;;
    v*)
        [[ $# -eq 1 ]] || exit 2
        tag=$1
        git cat-file -e "$tag^{commit}" 2> /dev/null ||
            die "tag $tag not found locally; run: git fetch --tags"
        refs=$(git ls-remote "$repo_url" "refs/tags/$tag" "refs/tags/$tag^{}")
        commit=$(awk -F'\t' '$2 ~ /\^\{\}$/ { print $1 }' <<< "$refs")
        [[ -n $commit ]] || commit=$(awk -F'\t' '$2 !~ /\^\{\}$/ { print $1 }' <<< "$refs")
        [[ -n $commit ]] || die "tag $tag not found on $repo_url"
        work=$(mktemp -d)
        trap 'rm -rf "$work"' EXIT
        git show "$tag:Cargo.lock" > "$work/Cargo.lock"
        git show "$tag:package-lock.json" > "$work/package-lock.json"
        mkdir -p "$out"
        rm -f "$out/forager-src.tar.gz"
        generate_sources "$work/Cargo.lock" "$work/package-lock.json"
        render tag "$tag" "$commit" "$canonical" "$packaged_manifest" \
            "$out/$app_id.json"
        echo "Rendered $out/$app_id.json for $tag at $commit."
        echo "$out/ is a reference for the hand-written submission manifest, not the submission; see docs/flathub.md."
        ;;
    *)
        echo "Usage: $0 --from-checkout | <tag> | --self-test" >&2
        exit 2
        ;;
esac
