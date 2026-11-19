#!/usr/bin/env bash
# Compare the installed test app's output to the same pinned aarch64 files
# run natively on the device. Stage/install the test app's rootfs first.
set -euo pipefail
cd "$(dirname "$0")/.."
SERIAL=${1:?pass adb serial}
OUT=${2:?pass local evidence directory}
archive=${3:?pass pinned Alpine archive}
source scripts/step3-device.sh
scripts/build-step3-fixtures.sh
base=/data/local/tmp/pi-linux
remote=$("${adb[@]}" shell -T "mkdir -p $base && mktemp -d $base/step3.XXXXXX")
[[ $remote =~ ^/data/local/tmp/pi-linux/step3\.[[:alnum:]]{6}$ ]] || exit 2
printf '%s\n' "$remote" > "$OUT/native-scratch.txt"
trap '"${adb[@]}" shell -T "rm -rf -- $remote" >/dev/null || true' EXIT
mini=$remote/rootfs
loader=$mini/lib/ld-musl-aarch64.so.1
busybox=$mini/bin/busybox
"${adb[@]}" push "$archive" "$remote/alpine.tar.gz" >"$OUT/native-stage.txt"
"${adb[@]}" shell -T "mkdir -p $mini $remote/bin && tar -xzf $remote/alpine.tar.gz -C $mini"
printf '#!/system/bin/sh\nexec %s %s cat "$@"\n' "$loader" "$busybox" | \
    "${adb[@]}" shell -T "cat > $remote/bin/cat && chmod 700 $remote/bin/cat"
for bench in arith qsort; do
    "${adb[@]}" push "build/$bench" "$remote/$bench" >>"$OUT/native-stage.txt"
    "${adb[@]}" shell -T "chmod 700 $remote/$bench"
    app_stage "build/$bench" "files/rootfs/step3/$bench"
done
native() {
    local label=$1 command=$2 status=0
    "${adb[@]}" shell -T "export LC_ALL=C; $command" \
        >"$OUT/native.$label.stdout" 2>"$OUT/native.$label.stderr" || status=$?
    printf '%d\n' "$status" > "$OUT/native.$label.status"
}
# /step3 is needed for the native-vs-app tree comparison too.
"${adb[@]}" shell -T "mkdir -p $mini/step3"
native ls "$loader $busybox ls $mini"
native pipeline "PATH=$remote/bin $loader $busybox sh -c 'echo hi | cat'"
native arith "$remote/arith"
native qsort "$remote/qsort"
for label in ls pipeline arith qsort; do
    grep -qx 0 "$OUT/native.$label.status"
done

printf 'cache\thost\tcommand\tsample\tresult\n' > "$OUT/correctness.tsv"
failures=0
run_case() {
    local host=$1 mode=$2 label=$3 i=$4 args=$5 id=$1-$2-$3-$4 result
    if app_run "$id" "$host" --es cache "$mode" --es argv "$args" &&
        python3 - "$OUT/$id.json" "$OUT/native.$label" <<'PY'
import base64, json, pathlib, sys
p, native = sys.argv[1:]
r = json.load(open(p))
assert r['rc'] == 0 and r['status'] == 0, r
for stream in ('stdout', 'stderr'):
    expected = pathlib.Path(native + '.' + stream).read_bytes()
    assert base64.b64decode(r[stream + '_b64']) == expected, (p, stream)
    assert r[stream + '_bytes'] == len(expected), (p, stream)
PY
    then result=match; else result=failed; failures=$((failures + 1)); fi
    printf '%s\t%s\t%s\t%s\t%s\n' "$mode" "$host" "$label" "$i" "$result" | tee -a "$OUT/correctness.tsv"
}
for mode in switch dual; do
    for host in in service; do
        run_case "$host" "$mode" ls 1 '["/bin/busybox","ls","/"]'
        run_case "$host" "$mode" pipeline 1 '["/bin/busybox","sh","-c","echo hi | cat"]'
    done
    for i in 1 2 3 4 5; do
        run_case in "$mode" arith "$i" '["/step3/arith"]'
        run_case in "$mode" qsort "$i" '["/step3/qsort"]'
    done
done
(( failures == 0 ))
