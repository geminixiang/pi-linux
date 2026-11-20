#!/usr/bin/env bash
# Freeze the Mac runner and its dylib for A/B measurements across rebuilds.
set -euo pipefail
cd "$(dirname "$0")/.."
out=${1:?usage: perf-freeze-runner.sh OUTPUT_DIRECTORY [DYLIB]}
lib=${2:-build/libpilinux.dylib}
mkdir -p "$out"
if [[ ! "$lib" -ef "$out/libpilinux.dylib" ]]; then cp "$lib" "$out/libpilinux.dylib"; fi
cc -std=c11 -Wall -Wextra -Werror -Iinclude tests/step8/run.c "$out/libpilinux.dylib" -o "$out/run"
id=$(otool -D "$out/libpilinux.dylib" | tail -n 1)
install_name_tool -change "$id" @loader_path/libpilinux.dylib "$out/run"
codesign --force --sign - "$out/run"
otool -L "$out/run" | grep -F '@loader_path/libpilinux.dylib '
