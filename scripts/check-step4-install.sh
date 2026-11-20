#!/usr/bin/env bash
# Compares the pinned guest bootstrap with a native Alpine extraction.
set -euo pipefail
cd "$(dirname "$0")/.."
archive=${1:?usage: check-step4-install.sh ARCHIVE [OUT]}
out=${2:-build/step4/install-check}
sha=4b14c18f7e90a063b61462ea1462a5732c154bf6adad594974fe6487cd98a8de
printf '%s  %s\n' "$sha" "$archive" | shasum -a 256 -c -
mkdir -p "$out"
run=$(mktemp -d "$out/run.XXXXXX")
mkdir "$run/store"
tar -xOzf "$archive" ./bin/busybox > "$run/busybox"
tar -xOzf "$archive" ./lib/ld-musl-aarch64.so.1 > "$run/musl"
build/store-embed --install "$run/store" "$archive" "$run/busybox" "$run/musl"
build/pilinux-mac fsck "$run/store" > "$run/fsck.txt"
build/pilinux-mac run --store "$run/store" --raw-store --log "$run/guest.log" /bin/busybox tar -cf - . > "$run/guest.tar"
DOCKER_HOST="unix://$HOME/.colima/pi-sandbox/docker.sock" docker run --pull=never --rm -i alpine:3.24 sh -ec '
    mkdir /native
    tar -xzpf - -C /native
    exec tar -cf - -C /native .
' < "$archive" > "$run/native.tar"
for side in native guest; do
    python3 scripts/step2a-tree-manifest.py "$run/$side.tar" > "$run/$side.tree"
done
diff -u "$run/native.tree" "$run/guest.tree"
shasum -a 256 "$run/native.tree" "$run/guest.tree"
printf 'Install tree matches: %s\n' "$run"
