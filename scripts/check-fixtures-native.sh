#!/usr/bin/env bash
# The other half of "the same ELF on pi-linux and the reference VM". `make check` runs the
# guest fixtures under pi-linux; this runs every fixture that carries that sentence on real
# Linux aarch64, in the pinned Alpine container, with the arguments `make check` gives it.
# A fixture that passes only under pi-linux asserts our behaviour, not Linux's.
#
# usage: scripts/check-fixtures-native.sh [FIXTURE...]
#
# NATIVE_SKIP names fixtures to leave out (the workflow says why it sets it). The container
# gets the reference VM's descriptor limits, 1024 and 524288, whatever the host's are.
#
# On the Mac it goes through Docker's Linux VM (DOCKER_HOST, or the colima profile the
# other drivers use); on a Linux arm64 host it uses the local Docker and, with CLANG set,
# that compiler instead of the NDK's (.github/workflows/check.yml: CLANG=clang). Another
# compiler builds without the warning set: that is `make check`'s job, with the NDK's.
set -euo pipefail
cd "$(dirname "$0")/.."
[[ $(uname -s) == Linux ]] || export DOCKER_HOST=${DOCKER_HOST:-unix://$HOME/.colima/pi-sandbox/docker.sock}
image=alpine@sha256:f59abe656b692d901e184be3445e084786602108599d2a51d229c0f5a48c71bf

if [[ $# -gt 0 ]]; then fixtures=("$@"); else
    fixtures=()
    while IFS= read -r file; do
        name=${file#tests/}; fixtures+=("${name%.c}")
    done < <(grep -l 'on pi-linux and the reference VM' tests/*.c)
fi
for skip in ${NATIVE_SKIP:-}; do
    kept=()
    for f in "${fixtures[@]}"; do [[ $f == "$skip" ]] || kept+=("$f"); done
    [[ ${#kept[@]} == "${#fixtures[@]}" ]] || echo "native: $skip: skipped (NATIVE_SKIP)"
    fixtures=("${kept[@]}")
done
# shellcheck disable=SC2046
make ${CLANG:+CLANG="$CLANG" WARN=} $(printf 'build/%s ' "${fixtures[@]}") > /dev/null

# The arguments of each run; /fixtures is the read-only directory of the binaries.
runs() {
    case $1 in
    step8-shared-map) printf '%s\n' /tmp/shared-data '/tmp/share-writable w' '/tmp/allocate a' /root/shared-data '/root/allocate a' ;;
    futex-shared-file) printf '%s\n' /tmp '/dev/shm /fixtures/futex-shared-file' ;;
    fifo) printf '%s\n' / /dev/shm ;;
    unix-socket|unix-rights|read-full) printf '%s\n' '' / ;;
    *) echo '' ;;
    esac
}
plan=$(for f in "${fixtures[@]}"; do runs "$f" | while IFS= read -r args; do printf '%s %s\n' "$f" "$args"; done; done)
stage=$(mktemp -d "$PWD/build/native.XXXXXX")
trap 'rm -rf "$stage"' EXIT
for f in "${fixtures[@]}"; do cp "build/$f" "$stage/"; done

# shellcheck disable=SC2016
docker run -i --rm --platform linux/arm64 --ulimit nofile=1024:524288 --tmpfs /tmp --tmpfs /dev/shm \
    -v "$stage:/fixtures:ro" "$image" /bin/sh -c '
    echo "native: Linux $(uname -r) $(uname -m)"
    failed=0
    while read -r name args; do
        [ -n "$name" ] || continue
        status=0
        out=$(cd / && timeout 120 /fixtures/$name $args 2>&1) || status=$?
        if [ $status = 0 ]; then echo "native: $name $args: passed"; else
            failed=$((failed + 1)); echo "native: $name $args: FAILED (exit $status)"; echo "$out" | tail -5
        fi
    done
    echo "native: $failed failed"
    [ $failed = 0 ]
' sh <<< "$plan"
