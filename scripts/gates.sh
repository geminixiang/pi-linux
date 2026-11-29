#!/usr/bin/env bash
# The parity gates of AGENTS.md for the build in this tree, against the aarch64 Alpine VM:
# BusyBox's own suite (the same failures on both sides), the scoped musl libc-test, and the
# step 7 workload (apk, Python, git, curl; tree hash). Each compares the guest with the
# native run of the same binaries; none uses a golden file. Two quick ones ride along:
# `fixtures` runs make check's guest fixtures on native Linux
# (scripts/check-fixtures-native.sh) and `boundary` compares calls with arguments at the
# edges (scripts/check-boundary.sh).
#
# usage: scripts/gates.sh [NAME] [busybox|libc|step7|fixtures|boundary]...   (all by default)
#
# Evidence goes to build/gates-NAME (default: the short commit id); gates.log has one
# line per gate. Exit 1 unless every gate ran and passed.
#
# Inputs are fetched once into build/gate-inputs and checked against the SHA-256 the gate
# scripts pin; libc-test is built there once, in the pinned Alpine image. Needs Docker
# with a Linux arm64 kernel: DOCKER_HOST, or the colima profile the other drivers use.
# STEP7_DNS (default 1.1.1.1) is the resolver the guest uses; STEP7_TEST_APK, if set, is
# passed on to scripts/check-step7.sh for the CPython suite.
set -uo pipefail
cd "$(dirname "$0")/.."
name=$(git rev-parse --short HEAD)
gates='^(busybox|libc|step7|fixtures|boundary)$'
if [[ $# -gt 0 && ! $1 =~ $gates ]]; then name=$1; shift; fi
[[ $# -gt 0 ]] || set -- fixtures boundary busybox libc step7
for gate in "$@"; do
    [[ $gate =~ $gates ]] || { sed -n '2,19p' "$0" >&2; exit 2; }
done

export DOCKER_HOST=${DOCKER_HOST:-unix://$HOME/.colima/pi-sandbox/docker.sock}
image=alpine@sha256:f59abe656b692d901e184be3445e084786602108599d2a51d229c0f5a48c71bf
libc_test=63e36e934e8f2bedf645303a90b64098e2af6c8f
g=$PWD/build/gate-inputs
d=$PWD/build/gates-$name
mkdir -p "$g" "$d"
log=$d/gates.log
say() { printf '%s %s\n' "$(date +%T)" "$*" | tee -a "$log"; }

fetch() {  # FILE SHA256 URL
    local sum="$2  $g/$1"
    if ! shasum -a 256 -c - <<< "$sum" > /dev/null 2>&1; then
        curl -fsSL --retry 3 -o "$g/$1" "$3" || { echo "gates: cannot fetch $3" >&2; exit 3; }
        shasum -a 256 -c - <<< "$sum" > /dev/null || { echo "gates: $1 is not the pinned file" >&2; exit 3; }
    fi
}
fetch alpine.tar.gz 4b14c18f7e90a063b61462ea1462a5732c154bf6adad594974fe6487cd98a8de \
    https://dl-cdn.alpinelinux.org/alpine/v3.24/releases/aarch64/alpine-minirootfs-3.24.4-aarch64.tar.gz
for gate in "$@"; do
    case $gate in
    busybox)
        fetch busybox-1.37.0.tar.bz2 3311dff32e746499f4df0d5df04d7eb396382d7e108bb9250e7b519b837043a4 \
            https://busybox.net/downloads/busybox-1.37.0.tar.bz2
        fetch busyboxconfig 65b29f6085cd79ab5f032d7e4299534a86c3efad240e78c16186a19bf847fcca \
            https://gitlab.alpinelinux.org/alpine/aports/-/raw/3.24-stable/main/busybox/busyboxconfig ;;
    libc)
        if ! compgen -G "$g/libc-test/src/functional/*.exe" > /dev/null; then
            rm -rf "$g/libc-test.part"
            git clone -q https://repo.or.cz/libc-test.git "$g/libc-test.part" &&
                git -C "$g/libc-test.part" checkout -q "$libc_test" || { echo 'gates: cannot fetch libc-test' >&2; exit 3; }
            # Its make also runs every case in the VM; only the binaries are used here.
            docker run --rm --platform linux/arm64 -v "$g/libc-test.part:/libc-test" "$image" /bin/sh -c \
                'apk add --no-cache build-base > /dev/null && make -C /libc-test -k -j4 > /libc-test/build.log 2>&1; true'
            compgen -G "$g/libc-test.part/src/functional/*.exe" > /dev/null ||
                { echo "gates: libc-test did not build (see $g/libc-test.part/build.log)" >&2; exit 3; }
            mv "$g/libc-test.part" "$g/libc-test"
        fi ;;
    esac
done

make build/pilinux-mac build/store-embed build/step7-startup > "$d/build.log" 2>&1 ||
    { echo "gates: the build failed (see $d/build.log)" >&2; exit 3; }
: > "$log"
{ git rev-parse HEAD; git status --short | grep -v '^??'; } >> "$log"
failed=0
for gate in "$@"; do
    rm -rf "${d:?}/$gate"
    case $gate in
    busybox)
        bash scripts/check-step4-busybox.sh "$g/alpine.tar.gz" "$g/busybox-1.37.0.tar.bz2" "$g/busyboxconfig" "$d/busybox" > "$d/busybox.log" 2>&1
        status=$?; summary=$(grep -E 'unique failures|Guest / native' "$d/busybox.log" | tr '\n' ';') ;;
    libc)
        python3 scripts/check-step5-libc.py "$g/alpine.tar.gz" "$g/libc-test" "$d/libc" > "$d/libc.log" 2>&1
        status=$?; summary=$(tail -1 "$d/libc.log") ;;
    step7)
        bash scripts/check-step7.sh "$g/alpine.tar.gz" "${STEP7_DNS:-1.1.1.1}" "$d/step7" > "$d/step7.log" 2>&1
        status=$?; summary=$(grep -E 'Reference:|native only|guest only|Total tests|ratio' "$d/step7.log" | tail -4 | tr '\n' ';') ;;
    fixtures)
        bash scripts/check-fixtures-native.sh > "$d/fixtures.log" 2>&1
        status=$?; summary="$(grep -c ': passed$' "$d/fixtures.log") runs passed on $(sed -n 's/^native: \(Linux [^ ]*\).*/\1/p' "$d/fixtures.log"), $(tail -1 "$d/fixtures.log" | sed 's/^native: //')" ;;
    boundary)
        bash scripts/check-boundary.sh "$d/boundary" > "$d/boundary.log" 2>&1
        status=$?; summary=$(tail -1 "$d/boundary.log" | sed 's/^boundary: //') ;;
    esac
    say "$gate: exit $status $summary"
    [[ $status == 0 ]] || failed=1
done
say "$([[ $failed == 0 ]] && echo 'gates passed' || echo 'GATES FAILED')"
exit $failed
