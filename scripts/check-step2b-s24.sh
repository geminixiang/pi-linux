#!/usr/bin/env bash
# Native Android cannot use the Alpine PT_INTERP absolute path. Invoke the
# extracted interpreter explicitly and arrange for PATH to find BusyBox cat.
set -euo pipefail
cd "$(dirname "$0")/.."
serial=${1:?pass the S24 adb serial}
source scripts/s24-host.sh
is_s24 "$serial" || { echo 'not the S24 serial' >&2; exit 2; }
work=${2:-/tmp/pi-linux-design-work}
out=${3:-build/step2b-s24}
mkdir -p "$out"
make build/pilinux-android build/t1-android build/step2b-process
adb=(adb -s "$serial")
base=/data/local/tmp/pi-linux
remote=$("${adb[@]}" shell -T "mkdir -p $base && mktemp -d $base/step2b.XXXXXX")
[[ $remote =~ ^/data/local/tmp/pi-linux/step2b\.[[:alnum:]]{6}$ ]] || exit 2
trap '"${adb[@]}" shell -T "rm -rf -- $remote" >/dev/null || true' EXIT
mini=$remote/rootfs
app=$remote/pilinux
loader=$mini/lib/ld-musl-aarch64.so.1
busybox=$mini/bin/busybox
"${adb[@]}" push build/pilinux-android "$app" >/dev/null
"${adb[@]}" push build/t1-android "$remote/t1" >/dev/null
"${adb[@]}" push build/step2b-process "$remote/step2b-process" >/dev/null
"${adb[@]}" push "$work/alpine-minirootfs-3.24.4-aarch64.tar.gz" "$remote/alpine.tar.gz" >/dev/null
printf '#!/system/bin/sh\nexec %s %s cat "$@"\n' "$loader" "$busybox" > "$out/cat"
"${adb[@]}" shell -T "mkdir -p $mini $remote/bin && chmod 700 $app $remote/t1 $remote/step2b-process && tar -xzf $remote/alpine.tar.gz -C $mini"
"${adb[@]}" push "$out/cat" "$remote/bin/cat" >/dev/null
"${adb[@]}" shell -T "chmod 700 $remote/bin/cat && $remote/t1" | tee "$out/t1.txt"

quote() { local s=${1//\'/\'\\\'\'}; printf "'%s'" "$s"; }
invoke() {
    local label=$1 status=0
    "${adb[@]}" shell -T "cd $remote && export LC_ALL=C && $2" > "$out/$label.stdout" 2> "$out/$label.stderr" || status=$?
    printf '%s\n' "$status" > "$out/$label.status"
}
invoke t2.native "$remote/step2b-process"
invoke t2.guest "$app run --root $remote /step2b-process"
for field in stdout stderr status; do diff -u "$out/t2.native.$field" "$out/t2.guest.$field"; done
grep -qx 0 "$out/t2.native.status"
printf 'S24 T2: fork/COW, pipe, wait, SIGCHLD and sigreturn match\n'
invoke pipeline.native "PATH=$remote/bin $loader $busybox sh -c 'echo hi | cat'"
invoke pipeline.guest "$app run --root $mini --log $remote/pipeline.log /bin/busybox sh -c 'echo hi | cat'"
for field in stdout stderr status; do diff -u "$out/pipeline.native.$field" "$out/pipeline.guest.$field"; done
printf 'hi\n' | diff -u - "$out/pipeline.native.stdout"
grep -qx 0 "$out/pipeline.native.status"
printf 'S24 BusyBox pipeline: stdout, stderr, status match\n'

start=$(quote "$(cat scripts/step2b-startup.sh)")
native="time -p $loader $busybox sh -c $start sh $busybox $loader"
guest="time -p $app run --root $mini --log $remote/startup.log /bin/busybox sh -c $start sh /bin/busybox"
printf '# S24 1,000 external BusyBox true runs, %s (%s)\n' "$(date +%F)" "$(git rev-parse --short HEAD)" | tee "$out/startup.samples"
for i in 1 2 3 4 5; do
    modes=(native guest)
    if (( i % 2 == 0 )); then modes=(guest native); fi
    for mode in "${modes[@]}"; do
        label="startup.$mode.$i"
        invoke "$label" "${!mode}"
        grep -qx 0 "$out/$label.status"
        [[ ! -s "$out/$label.stdout" ]]
        elapsed=$(awk '/^real[[:space:]]+[0-9]+\.[0-9]+[[:space:]]*$/{print $2; ++n; next}
            /^(user|sys)[[:space:]]+[0-9]+\.[0-9]+[[:space:]]*$/{next}
            {print "unexpected startup stderr: " $0 > "/dev/stderr"; bad=1}
            END{if (bad || n!=1) exit 1}' "$out/$label.stderr")
        printf '%s %d %s\n' "$mode" "$i" "$elapsed" | tee -a "$out/startup.samples"
    done
done
awk '$1 != "#" { if (!( $1 in min) || $3 < min[$1]) min[$1]=$3 }
    END {if(min["native"]<=0 || min["guest"]<=0)exit 1;
         printf "1,000 × busybox true: %.3f s native, %.3f s translated (%.3fx)\n",min["native"],min["guest"],min["guest"]/min["native"]}' \
    "$out/startup.samples" | tee "$out/startup.summary"
