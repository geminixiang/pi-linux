#!/usr/bin/env bash
# Builds what pi-mobile consumes through PI_LINUX_DIR (docs/embedding.md):
#   jniLibs/arm64-v8a/libpilinux.so, libpilinux_embed.so
#   assets/pi-linux/rootfs.tgz, busybox, ld-musl-aarch64.so.1
#   pi-linux-embed.json (revision, ABI, toolchain, sizes and SHA-256 of every file)
# Usage: scripts/build-embed-artifact.sh [OUT] (default build/embed-artifact).
# The pinned minirootfs is taken from ALPINE_ARCHIVE or downloaded once into build/.
# The release workflow (.github/workflows/embed-release.yml) runs this same script;
# with the same NDK (r30, 30.0.16248370) and rustc (1.98.0) on macOS the .so bytes match.
set -euo pipefail
cd "$(dirname "$0")/.."
out=${1:-build/embed-artifact}
name=alpine-minirootfs-3.24.4-aarch64.tar.gz
sha=4b14c18f7e90a063b61462ea1462a5732c154bf6adad594974fe6487cd98a8de
url=https://dl-cdn.alpinelinux.org/alpine/v3.24/releases/aarch64/$name
archive=${ALPINE_ARCHIVE:-build/$name}
if [[ ! -f $archive ]]; then
    mkdir -p "$(dirname "$archive")"
    curl -fsSL -o "$archive.part" "$url"
    mv "$archive.part" "$archive"
fi
printf '%s  %s\n' "$sha" "$archive" | shasum -a 256 -c - >/dev/null

ndk=${NDK:-${ANDROID_HOME:-$HOME/Library/Android/sdk}/ndk/30.0.16248370}
make NDK="$ndk" build/libpilinux.so build/libpilinux_embed.so build/embed-open >&2
strip=("$ndk"/toolchains/llvm/prebuilt/*/bin/llvm-strip)
revision=$(git rev-parse HEAD)
dirty=false
if [[ -n $(git status --porcelain --untracked-files=no) ]]; then dirty=true; fi

rm -rf "$out.tmp"
mkdir -p "$out.tmp/jniLibs/arm64-v8a" "$out.tmp/assets/pi-linux"
for lib in libpilinux.so libpilinux_embed.so; do
    "${strip[0]}" --strip-unneeded -o "$out.tmp/jniLibs/arm64-v8a/$lib" "build/$lib"
    # Public artifacts carry no host paths (and so do not depend on where they were built).
    if grep -aqF "$HOME" "$out.tmp/jniLibs/arm64-v8a/$lib"; then
        echo "$lib contains a host path" >&2
        exit 1
    fi
done
rustc_version=$(rustc -V)
ndk_revision=$(sed -n 's/^Pkg.Revision = //p' "$ndk/source.properties")
cp "$archive" "$out.tmp/assets/pi-linux/rootfs.tgz"
tar -xOzf "$archive" ./bin/busybox > "$out.tmp/assets/pi-linux/busybox"
tar -xOzf "$archive" ./lib/ld-musl-aarch64.so.1 > "$out.tmp/assets/pi-linux/ld-musl-aarch64.so.1"

# The assets must install and run: the same pe_open on the Mac, without pi-env.
check=$(mktemp -d)
trap 'rm -rf "$check"' EXIT
build/embed-open "$check/store" "$out.tmp/assets/pi-linux/rootfs.tgz" "$out.tmp/assets/pi-linux/busybox" \
    "$out.tmp/assets/pi-linux/ld-musl-aarch64.so.1" - /bin/sh -c 'cat /etc/alpine-release; apk --version' >&2

files=$(cd "$out.tmp" && find jniLibs assets -type f | LC_ALL=C sort)
{
    printf '{\n  "format": 1,\n  "revision": "%s",\n  "dirty": %s,\n  "abi": "arm64-v8a",\n' "$revision" "$dirty"
    printf '  "jniClass": "dev.geminixiang.pimobile.linux.Native",\n  "library": "pilinux_embed",\n'
    printf '  "toolchain": {"rustc": "%s", "ndk": "%s"},\n' "$rustc_version" "$ndk_revision"
    printf '  "assetDir": "pi-linux",\n  "rootfs": {"name": "%s", "sha256": "%s"},\n  "files": {\n' "$name" "$sha"
    sep=''
    for f in $files; do
        printf '%s    "%s": {"bytes": %s, "sha256": "%s"}' "$sep" "$f" "$(wc -c < "$out.tmp/$f" | tr -d ' ')" \
            "$(shasum -a 256 "$out.tmp/$f" | cut -d' ' -f1)"
        sep=$',\n'
    done
    printf '\n  }\n}\n'
} > "$out.tmp/pi-linux-embed.json"
rm -rf "$out"
mv "$out.tmp" "$out"
cat "$out/pi-linux-embed.json"
