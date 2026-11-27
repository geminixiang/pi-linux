#!/usr/bin/env bash
# The 100 install/uninstall cycles of the device gate (scripts/check-emulator-cycles.sh)
# on the Mac: Python, Git and curl added and removed offline in one StoreFs
# store, one command per cycle. After cycle 1 the object store must stay flat
# (file count and payload bytes), and every close must pass the pool audit
# with the same number of retained frames.
set -euo pipefail
cd "$(dirname "$0")/.."
archive=${1:?usage: check-cycles-mac.sh ALPINE_ARCHIVE [OUT] [COUNT]}
out=${2:-build/kernel-lock/cycles}
count=${3:-100}
stage=${STEP7_STAGE:-build/step7/mac-matched-groups/run.2Cue5M/stage.tar}
printf '%s  %s\n' 4b14c18f7e90a063b61462ea1462a5732c154bf6adad594974fe6487cd98a8de "$archive" | shasum -a 256 -c - > /dev/null
make build/pilinux-mac build/store-embed > /dev/null
mkdir -p "$out"
run=$(cd "$out" && mktemp -d "$PWD/run.XXXXXX")
store=$run/store
mkdir "$store"
tar -xOzf "$archive" ./bin/busybox > "$run/busybox"
tar -xOzf "$archive" ./lib/ld-musl-aarch64.so.1 > "$run/musl"
build/store-embed --install "$store" "$archive" "$run/busybox" "$run/musl"
build/store-embed --copy "$store" /step7-stage.tar "$stage"
build/pilinux-mac run --store "$store" /bin/busybox sh -ec 'tar -xf /step7-stage.tar && rm /step7-stage.tar'
cycle='apk() { /sbin/apk --repositories-file /step7/repositories --no-network "$@"; }
apk add python3 git curl >&2
apk info -e python3 git curl >&2
apk del python3 git curl >&2
for package in python3 git curl; do if apk info -e "$package"; then exit 51; fi; done
: > /var/log/apk.log
sync'
printf 'cycle\tseconds\tretained_frames\tobjects\tpayload_bytes\tstore_KiB\n' > "$run/cycles.tsv"
for ((i = 1; i <= count; i++)); do
    start=$(perl -MTime::HiRes=time -e 'printf "%.3f", time')
    PL_CHECK_POOL=1 build/pilinux-mac run --store "$store" /bin/busybox sh -ec "$cycle" > "$run/cycle.out" 2> "$run/cycle.err" \
        || { echo "cycle $i failed"; tail -5 "$run/cycle.err"; exit 1; }
    end=$(perl -MTime::HiRes=time -e 'printf "%.3f", time')
    frames=$(sed -n 's/^pool references consistent: \([0-9]*\) retained frames$/\1/p' "$run/cycle.err")
    [[ -n $frames ]] || { echo "cycle $i: no pool audit"; tail -5 "$run/cycle.err"; exit 1; }
    objects=$(find "$store/obj" -type f | wc -l | tr -d ' ')
    payload=$(find "$store/obj" -type f -exec stat -f %z {} + | awk '{ t += $1 } END { print t + 0 }')
    printf '%d\t%.2f\t%s\t%s\t%s\t%s\n' "$i" "$(echo "$end - $start" | bc)" "$frames" "$objects" "$payload" "$(du -sk "$store" | cut -f1)" >> "$run/cycles.tsv"
    if (( i == 1 )); then base="$frames $objects $payload"
    elif [[ "$frames $objects $payload" != "$base" ]]; then
        echo "drift at cycle $i: frames/objects/payload $frames $objects $payload, cycle 1 $base"; exit 1
    fi
done
echo "cycles: $count flat at retained frames/objects/payload $base; evidence $run/cycles.tsv"
rm -rf "$store"
