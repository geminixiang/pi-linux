#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
ndk=${NDK:-${ANDROID_HOME:-$HOME/Library/Android/sdk}/ndk/30.0.16248370}
make NDK="$ndk" build/arith build/qsort
clang=("$ndk"/toolchains/llvm/prebuilt/*/bin/clang)
"${clang[0]}" --target=aarch64-linux-gnu -nostdlib -static -fuse-ld=lld \
    -Wl,-z,max-page-size=16384 tests/step3-guest.S -o build/step3-guest
