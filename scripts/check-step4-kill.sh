#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
archive=${1:?usage: check-step4-kill.sh ALPINE_ARCHIVE [OUT] [COUNT]}
out=${2:-build/step4/kill-check}
count=${3:-1000}
mkdir -p "$out"
run=$(mktemp -d "$out/run.XXXXXX")
mkdir "$run/baseline"
tar -xOzf "$archive" ./bin/busybox > "$run/busybox"
tar -xOzf "$archive" ./lib/ld-musl-aarch64.so.1 > "$run/musl"
export DOCKER_HOST="unix://$HOME/.colima/pi-sandbox/docker.sock"
docker run --pull=never --rm alpine:3.24 sh -ec '
    mkdir -p /files/opt/step4
    for i in $(seq 1 192); do printf "payload-%s\n" "$i" > "/files/opt/step4/$i"; done
    apk mkpkg -c none -F /files -I name:pi-step4-fixture -I version:1-r0 -I arch:aarch64 \
        -I description:step4-crash-fixture -I license:MIT --stdout
' > "$run/fixture.apk"
build/store-embed --install "$run/baseline" "$archive" "$run/busybox" "$run/musl"
build/store-embed --copy "$run/baseline" /fixture.apk "$run/fixture.apk"
printf 'Kill-test logs: %s\n' "$run"
python3 scripts/step4-kill-store.py "$run/baseline" "$run" --count "$count"
