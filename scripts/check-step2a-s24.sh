#!/usr/bin/env bash
# Only creates files under /data/local/tmp/pi-linux; no app or settings changes.
set -euo pipefail
cd "$(dirname "$0")/.."
serial=${1:?pass the S24 adb serial}
source scripts/s24-host.sh
is_s24 "$serial" || { echo "not the S24 serial" >&2; exit 2; }
work=${2:-/tmp/pi-linux-design-work}
out=${3:-build/step2a-s24}
mkdir -p "$out"
adb=(adb -s "$serial")
base=/data/local/tmp/pi-linux
remote=$("${adb[@]}" shell -T "mkdir -p $base && mktemp -d $base/step2a.XXXXXX")
[[ $remote =~ ^/data/local/tmp/pi-linux/step2a\.[[:alnum:]]{6}$ ]] || exit 2
trap '"${adb[@]}" shell -T "rm -rf -- $remote" >/dev/null || true' EXIT
mini=$remote/rootfs
app=$remote/pilinux
loader=$mini/lib/ld-musl-aarch64.so.1
busybox=$mini/bin/busybox
"${adb[@]}" shell -T "mkdir -p $mini"
"${adb[@]}" push build/pilinux-android "$app"
"${adb[@]}" push build/t1-android "$remote/t1"
"${adb[@]}" push "$work/alpine-minirootfs-3.24.4-aarch64.tar.gz" "$remote/alpine.tar.gz"
"${adb[@]}" shell -T "chmod 700 $app $remote/t1 && tar -xzf $remote/alpine.tar.gz -C $mini"
"${adb[@]}" shell -T "$remote/t1" | tee "$out/t1.txt"

invoke() {
    local dest=$1 status=0
    "${adb[@]}" shell -T "cd $remote && export LC_ALL=C && $2" > "$out/$dest.stdout" 2> "$out/$dest.stderr" || status=$?
    printf '%s\n' "$status" > "$out/$dest.status"
}

# Use the very same interpreter and BusyBox on both native and translated arms.
for mode in android-root minirootfs; do
    if [[ $mode == android-root ]]; then
        program="--root / --interp $loader $busybox"
        path=/
    else
        program="--root $mini /bin/busybox"
        path=$mini
    fi
    invoke "$mode.native" "$loader $busybox ls $path"
    invoke "$mode.guest" "$app run --log $remote/$mode.log $program ls /"
    for field in stdout stderr status; do
        diff -u "$out/$mode.native.$field" "$out/$mode.guest.$field"
    done
    [[ $mode != minirootfs ]] || grep -qx 0 "$out/$mode.guest.status"
    for attempt in 1 2 3 4 5; do
        invoke "$mode.stats.$attempt" "$app run --stats --log $remote/$mode.log $program ls /"
        cmp "$out/$mode.native.status" "$out/$mode.stats.$attempt.status"
        cmp "$out/$mode.native.stdout" "$out/$mode.stats.$attempt.stdout"
        grep -v '^blocks=' "$out/$mode.stats.$attempt.stderr" > "$out/$mode.stats.$attempt.guest-stderr" || [[ $? == 1 ]]
        cmp "$out/$mode.native.stderr" "$out/$mode.stats.$attempt.guest-stderr"
    done
    awk -F= '/^blocks=/{print $4, $0}' "$out/$mode".stats.*.stderr | sort -n | head -n 1 > "$out/$mode.min"
    [[ -s $out/$mode.min ]]
    invoke "$mode.regprof" "$app run --regprof --log $remote/$mode.log $program ls /"
    cmp "$out/$mode.native.status" "$out/$mode.regprof.status"
    cmp "$out/$mode.native.stdout" "$out/$mode.regprof.stdout"
    grep -v '^regprof ' "$out/$mode.regprof.stderr" > "$out/$mode.regprof.guest-stderr" || [[ $? == 1 ]]
    cmp "$out/$mode.native.stderr" "$out/$mode.regprof.guest-stderr"
    grep '^regprof ' "$out/$mode.regprof.stderr"
    "${adb[@]}" pull "$remote/$mode.log" "$out/$mode.log" >/dev/null
    printf '%s: stdout, stderr and status match\n' "$mode"
    awk '{ $1=""; print }' "$out/$mode.min"
done
