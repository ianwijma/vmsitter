#!/usr/bin/env bash
# Makes the vmsitter ISO. Everything runs in Docker, on plain files: no privileges,
# no devices, no loop mounts.
#
#   image/build.sh      ends with dist/vmsitter-<version>.iso, and next to it
#                       dist/vmsitter-<version>.packages.txt
#
#   VMSITTER_BINARY     a fixed (musl) vmsitter to put in, instead of building one here
#   VMSITTER_ISO_CACHE  downloads and build files, ~/.cache/vmsitter-iso when not set
set -euo pipefail

# The Alpine of the ISO. Its packages are the ones in this branch on the day of the
# build, each checked against the signed index. The two images are pinned.
ALPINE_BRANCH=v3.25
ALPINE_IMAGE=alpine@sha256:deacde40308b959536d03736c06b3d40e090189155a25fe244ec5c606cf9dc2e
RUST_IMAGE=rust@sha256:606fd313a0f49743ee2a7bd49a0914bab7deedb12791f3a846a34a4711db7ed2

ROOT=$(cd "$(dirname "$0")/.." && pwd -P)
CACHE=${VMSITTER_ISO_CACHE:-${XDG_CACHE_HOME:-$HOME/.cache}/vmsitter-iso}
VERSION=$(sed -n '/^\[package\]/,/^$/s/^version = "\(.*\)"$/\1/p' "$ROOT/Cargo.toml")
[ -n "$VERSION" ] || { echo "error: no version in Cargo.toml" >&2; exit 1; }

mkdir -p "$CACHE/apk" "$CACHE/cargo" "$CACHE/target" "$ROOT/dist"
WORK=$(mktemp -d "$CACHE/work.XXXXXX")
NAME=vmsitter-iso-$$
PROGRAM_PID=
cleanup() {
    docker rm -f "$NAME-program" "$NAME-image" >/dev/null 2>&1 || true
    [ -z "$PROGRAM_PID" ] || wait "$PROGRAM_PID" 2>/dev/null || true
    rm -rf "$WORK"
}
trap cleanup EXIT
trap 'exit 130' INT TERM

# The program and the image are built at the same time.
if [ -n "${VMSITTER_BINARY:-}" ]; then
    cp "$VMSITTER_BINARY" "$WORK/vmsitter"
else
    docker run --rm --name "$NAME-program" \
        -v "$ROOT:/src:ro" -v "$CACHE/cargo:/cargo" -v "$CACHE/target:/target" -v "$WORK:/work" \
        -e CARGO_HOME=/cargo -e CARGO_TARGET_DIR=/target -w /src \
        -e OWNER="$(id -u):$(id -g)" \
        "$RUST_IMAGE" sh -c '
            trap "chown -R $OWNER /cargo /target /work" EXIT
            if cargo build -q --locked --release; then
                cp /target/release/vmsitter /work/vmsitter.part
                mv /work/vmsitter.part /work/vmsitter
            else
                touch /work/failed
                exit 1
            fi' &
    PROGRAM_PID=$!
fi

docker run --rm --name "$NAME-image" \
    -v "$ROOT:/src:ro" -v "$CACHE/apk:/cache" -v "$WORK:/work" -v "$ROOT/dist:/out" \
    -e ALPINE_BRANCH="$ALPINE_BRANCH" -e VERSION="$VERSION" \
    -e OWNER="$(id -u):$(id -g)" \
    "$ALPINE_IMAGE" sh /src/image/inside.sh

(cd "$ROOT/dist" && sha256sum "vmsitter-$VERSION.iso")
