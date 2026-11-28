#!/usr/bin/env bash
# Compare the fixed Step 7 workload on StoreFs and in the aarch64 Alpine VM.
set -euo pipefail
cd "$(dirname "$0")/.."
archive=${1:?usage: check-step7.sh ALPINE_ARCHIVE GUEST_DNS_IP [OUT]}
dns=${2:?supply a DNS server reachable from the Mac}
out=${3:-build/step7/check}
image=alpine@sha256:f59abe656b692d901e184be3445e084786602108599d2a51d229c0f5a48c71bf
sha=4b14c18f7e90a063b61462ea1462a5732c154bf6adad594974fe6487cd98a8de
printf '%s  %s\n' "$sha" "$archive" | shasum -a 256 -c -
make build/pilinux-mac build/store-embed build/step7-startup
mkdir -p "$out"
run=$(cd "$out" && mktemp -d "$PWD/run.XXXXXX")
printf 'Step 7 evidence: %s\n' "$run"
cp "$archive" "$run/alpine.tar.gz"
if [[ -n ${STEP7_TEST_APK:-} ]]; then
    printf '%s  %s\n' 628b89eef88ae6e760d52c5e33aeb4fb52da8194def83f4b2ae92dc552ababf0 "$STEP7_TEST_APK" | shasum -a 256 -c -
    cp "$STEP7_TEST_APK" "$run/python3-tests-3.14.10-r2.apk"
fi
vm() {
    docker run --rm --pull=never --platform linux/arm64 --privileged --pid host \
        -v "$run:/out" -v "$PWD/scripts:/src:ro" -v "$PWD/tests:/src-tests:ro" \
        "$image" /bin/sh /src/step7-vm.sh "$@"
}
guest() { build/pilinux-mac run --store "$store" "$@"; }
apk=(/sbin/apk --repositories-file /step7/repositories --no-network add python3 git curl)
vm prepare
vm install
mkdir "$run/staged"
tar -xOzf "$archive" ./bin/busybox > "$run/busybox"
tar -xOzf "$archive" ./lib/ld-musl-aarch64.so.1 > "$run/musl"
store="$run/staged"
build/store-embed --install "$store" "$archive" "$run/busybox" "$run/musl"
build/store-embed --copy "$store" /step7-stage.tar "$run/stage.tar"
guest /bin/busybox sh -ec 'tar -xf /step7-stage.tar && rm /step7-stage.tar'
store="$run/installed"
cp -cR "$run/staged" "$store"
PL_WALL_PROFILE="$run/install.wall.tsv" PL_MEMORY_PROFILE="$run/install.mem.tsv" PL_CHECK_POOL=1 \
    guest --log "$run/install.xlat" "${apk[@]}" > "$run/guest.install.out" 2> "$run/install.err"
guest /bin/busybox rm -r /step7
guest --raw-store /bin/busybox tar -cf - . > "$run/guest.tar"
for side in native guest; do
    python3 scripts/step2a-tree-manifest.py "$run/$side.tar" > "$run/$side.raw.tree"
    python3 scripts/step2a-tree-manifest.py --normalize-apk-log-time "$run/$side.tar" > "$run/$side.tree"
done
cmp "$run/native.install.0.out" "$run/guest.install.out"
cmp "$run/native.tree" "$run/guest.tree"
shasum -a 256 "$run/guest.tree"

# No download or staging inside either timed command; run serially.
for i in 1 2 3 4 5; do
    vm time "$i"
    store="$run/timed-$i"
    cp -cR "$run/staged" "$store"
    /usr/bin/time -p build/pilinux-mac run --store "$store" "${apk[@]}" \
        > "$run/guest.install.$i.out" 2> "$run/guest.install.$i.time"
    cmp "$run/native.install.$i.out" "$run/guest.install.$i.out"
    rm -r "$store"
done
vm workloads
store="$run/installed"
build/step7-startup "$store" 9 > "$run/startup.tsv" 2> "$run/startup.err"
PL_MEMORY_PROFILE="$run/startup.mem.tsv" build/step7-startup "$store" 1 > "$run/startup.profiled.tsv"
build/store-embed --copy "$store" /step7-workloads.sh tests/step7-workloads.sh
guest --dns "$dns" /bin/true
workload() {
    local work=$1 status=0
    shift
    PL_WALL_PROFILE="$run/$work.wall.tsv" PL_MEMORY_PROFILE="$run/$work.mem.tsv" PL_CHECK_POOL=1 \
        guest --log "$run/$work.xlat" /bin/sh /step7-workloads.sh "$work" "$@" \
        > "$run/guest.$work.out" 2> "$run/guest.$work.err" || status=$?
    printf '%s\n' "$status" > "$run/guest.$work.status"
}
rc=0
for work in python git gc clone curl; do
    workload "$work"
    cmp "$run/native.$work.status" "$run/guest.$work.status" || rc=1
    [[ $(<"$run/guest.$work.status") = 0 ]] || rc=1
    cmp "$run/native.$work.out" "$run/guest.$work.out" || rc=1
done
pkg=python3-tests-3.14.10-r2.apk
build/store-embed --copy "$store" "/$pkg" "$run/$pkg"
guest /sbin/apk --repositories-file /dev/null --no-network add "/$pkg" > "$run/guest.tests-install"
build/store-embed --copy "$store" /step7-python-ignore.txt tests/step7-python-ignore.txt
workload tests -v --ignorefile /step7-python-ignore.txt --randseed 20261120 --timeout 300 \
    test_grammar test_long test_float test_struct test_threading test_subprocess test_os
cmp "$run/native.tests.status" "$run/guest.tests.status" || rc=1
for work in install startup python git gc clone curl tests; do
    python3 scripts/step7-memory.py "$run/$work.mem.tsv" > "$run/$work.memory.json" || rc=1
done
python3 scripts/step7-compare.py "$run" || rc=1
exit "$rc"
