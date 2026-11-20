#!/usr/bin/env bash
# Requires exclusive use of the Step 3 AVD and the saved Step 4 VM reference.
set -euo pipefail
cd "$(dirname "$0")/.."
archive=${1:?usage: check-step4-emulator.sh ARCHIVE [VM_SUITE_RUN]}
reference=${2:-build/step4/followup/scoped/run.PXkkxI}
sdk=${ANDROID_HOME:-$HOME/Library/Android/sdk}
SERIAL=emulator-5554
mkdir -p build/emulator
OUT=$(mktemp -d "$PWD/build/emulator/step4.XXXXXX")
source scripts/step3-device.sh
printf 'Evidence: %s\n' "$OUT"
for input in "$reference"/{testsuite.tar,busyboxconfig,native.fail} \
    build/step4/install-check/run.WHzoG9/native.tree build/step4/apk-vm/{--version,info}.stdout; do
    test -s "$input" || { echo "Missing reference: $input"; exit 1; }
done
printf '4b14c18f7e90a063b61462ea1462a5732c154bf6adad594974fe6487cd98a8de  %s\n' "$archive" | shasum -a 256 -c -
if "$sdk/platform-tools/adb" devices | grep -q '^emulator-5554[[:space:]]'; then
    echo 'emulator-5554 already in use' >&2; exit 1
fi
scripts/build-step3-app.sh "$archive" > "$OUT/apk-build.log" 2>&1
shasum -a 256 build/step3-app/embedded.apk > "$OUT/apk-sha256.txt"
"$sdk/emulator/emulator" -avd pi-linux-step3-16k -port 5554 -no-window -no-audio \
    -no-snapshot -no-boot-anim -memory 2560 > "$OUT/emulator.log" 2>&1 &
emu=$!
cleanup() {
    "${adb[@]}" logcat -d -s pi-linux-test libc AndroidRuntime > "$OUT/app-logcat.txt" 2>&1 || true
    "${adb[@]}" uninstall "$pkg" > "$OUT/uninstall.txt" 2>&1 || true
    "${adb[@]}" emu kill > "$OUT/shutdown.txt" 2>&1 || true
    kill "$emu" 2>/dev/null || true
    wait "$emu" 2>/dev/null || true
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
booted=false
for ((i=0; i<90; i++)); do
    if [[ $("${adb[@]}" shell -T getprop sys.boot_completed 2>/dev/null || true) == 1 ]]; then
        booted=true; break
    fi
    kill -0 "$emu" 2>/dev/null || { tail -40 "$OUT/emulator.log"; exit 1; }
    sleep 1
done
"$booted"
"${adb[@]}" shell -T 'getprop ro.build.fingerprint; getprop ro.build.version.sdk; uname -m; getconf PAGE_SIZE; head -3 /proc/meminfo' | tee "$OUT/device.txt"
[[ $("${adb[@]}" shell -T getconf PAGE_SIZE) == 16384 ]]
"${adb[@]}" uninstall "$pkg" > "$OUT/previous-apk.txt" 2>&1 || true
"${adb[@]}" install build/step3-app/embedded.apk | tee "$OUT/install-apk.txt"
"${adb[@]}" shell -T "pm clear $pkg" | tee "$OUT/clear.txt"
grep -qx Success "$OUT/clear.txt"

mem_kib=$(awk '/^MemTotal:/ { print $2 }' "$OUT/device.txt")
ram_bytes=$((mem_kib * 1024 / 8))
printf 'ram_bytes=%d\n' "$ram_bytes" | tee "$OUT/pool.txt"
options=(--es cache dual --ez writable true --ez guard true --el ram_bytes "$ram_bytes")
check_result() {
    local id=$1 host=$2 status=$3
    jq -e --arg host "$host" --argjson status "$status" '
        .rc == 0 and .status == $status and .pid != null and
        (if $host == "in" then .pid == .ui_pid else .pid != .ui_pid end)' "$OUT/$id.json" >/dev/null || {
        jq . "$OUT/$id.json"; return 1;
    }
}
fetch_spool() {
    local id=$1 stream
    for stream in stdout stderr; do
        "${adb[@]}" exec-out run-as "$pkg" cat "files/results/$id.$stream" > "$OUT/$id.$stream"
        test "$(wc -c < "$OUT/$id.$stream" | tr -d ' ')" = "$(jq -r ".${stream}_bytes" "$OUT/$id.json")"
    done
}
run_guest() {
    local id=$1 host=$2 extras=$3; shift 3
    local argv
    argv=$(jq -cn --args '$ARGS.positional' -- "$@")
    case $extras in
        raw) set -- --ez raw true ;;
        network) set -- --ez network true ;;
        normal) set -- ;;
        *) return 2 ;;
    esac
    if [[ -n ${EMU_PROFILE:-} ]]; then set -- "$@" --es profile "$EMU_PROFILE"; fi
    if [[ ${EMU_VISIBLE:-0} == 1 ]]; then
        app_run_ui "$id" "$host" "${options[@]}" "$@" --ez spool true --es argv "$argv"
    else
        app_run "$id" "$host" "${options[@]}" "$@" --ez spool true --es argv "$argv"
    fi
    fetch_spool "$id"
}
stage_guest() {
    local id=$1 host=$2 input=$3 dest=$4 mode=$5
    "${adb[@]}" shell -T "run-as $pkg sh -c 'mkdir -p files/inputs && cat > files/inputs/$id'" < "$input"
    app_run "$id" "$host" "${options[@]}" --es op stage --es source "$id" --es dest "$dest" --ei mode "$mode"
    check_result "$id" "$host" null
}
if [[ ${EMU_ORACLES_ONLY:-0} == 1 ]]; then
    source scripts/check-emulator-oracles.sh
    exit 0
fi
for host in in service; do
    id=$host-bootstrap
    APP_TIMEOUT=90 app_run "$id" "$host" "${options[@]}" --es op bootstrap --ez spool true
    fetch_spool "$id"
    check_result "$id" "$host" null
    run_guest "$host-tree" "$host" raw /bin/busybox tar -cf - .
    check_result "$host-tree" "$host" 0
    python3 scripts/step2a-tree-manifest.py "$OUT/$host-tree.stdout" > "$OUT/$host.tree"
    diff -u build/step4/install-check/run.WHzoG9/native.tree "$OUT/$host.tree" > "$OUT/$host.tree.diff"
    shasum -a 256 "$OUT/$host.tree"
    for arg in --version info; do
        id=$host-apk-${arg#--}
        # `apk info` also tries to refresh indexes when repositories are
        # configured; isolate the local package database check from the link.
        if [[ $arg == info ]]; then
            run_guest "$id" "$host" normal /sbin/apk --repositories-file /dev/null --no-network info
        else
            run_guest "$id" "$host" normal /sbin/apk "$arg"
        fi
        check_result "$id" "$host" 0
        cmp "build/step4/apk-vm/$arg.stdout" "$OUT/$id.stdout"
        test ! -s "$OUT/$id.stderr"
    done
done

case ${EMU_PHASE:-} in
    stress) source scripts/check-emulator-stress.sh; exit 0 ;;
    step7) source scripts/check-emulator-step7.sh; exit 0 ;;
    kill) source scripts/check-emulator-kill.sh; exit 0 ;;
    cycles) source scripts/check-emulator-cycles.sh; exit 0 ;;
esac
if [[ ${EMU_NETWORK_ONLY:-0} == 1 ]]; then
    source scripts/check-emulator-network.sh
    exit 0
fi

startup=$(<scripts/step2b-startup.sh)
"${adb[@]}" shell -T 'mkdir -p /data/local/tmp/pi-step4-emulator'
for entry in bin/busybox lib/ld-musl-aarch64.so.1; do
    tar -xOzf "$archive" "./$entry" > "$OUT/${entry##*/}"
    "${adb[@]}" push "$OUT/${entry##*/}" /data/local/tmp/pi-step4-emulator/ > /dev/null
done
"${adb[@]}" shell -T 'chmod 755 /data/local/tmp/pi-step4-emulator/*'
for i in 1 2 3 4 5; do
    native=/data/local/tmp/pi-step4-emulator
    command="cd $native; time ./ld-musl-aarch64.so.1 ./busybox sh -c $(shell_quote "$startup") sh $native/busybox $native/ld-musl-aarch64.so.1"
    "${adb[@]}" shell -T "$command" > "$OUT/native-true-$i.stdout" 2> "$OUT/native-true-$i.time"
    test ! -s "$OUT/native-true-$i.stdout"
    APP_TIMEOUT=90 run_guest "service-true-$i" service normal /bin/busybox sh -c "$startup" sh /bin/busybox
    check_result "service-true-$i" service 0
    test ! -s "$OUT/service-true-$i.stdout" && test ! -s "$OUT/service-true-$i.stderr"
done

if [[ ${STEP4_FOCUS:-0} == 1 ]]; then
    # Isolate the first unreported test from the unmodified suite.
    { printf '\n'; awk 'NR>=284 && NR<=295 { if (NR==295) sub(/.$/, ""); print }' "$reference/testsuite/bc.tests"; } > "$OUT/bc.in"
    awk '{gsub(/65536/,"64");print}' "$OUT/bc.in" > "$OUT/bc-small.in"
    pipeline='data=$(bb cat "$1"); bb echo -ne "$data" | eval "bc 2>&1 | bc 2>&1 | md5sum 2>&1" > "$2"; bb cat "$2"'
    for variant in small full; do
        input=bc.in
        [[ $variant != small ]] || input=bc-small.in
        stage_guest "stage-bc-$variant" service "$OUT/$input" /bc.in 420
        "${adb[@]}" push "$OUT/$input" "$native/bc.in" > /dev/null
        native_pipeline="bb() { $native/ld-musl-aarch64.so.1 $native/busybox \"\$@\"; }; bc() { bb bc; }; md5sum() { bb md5sum; }; $pipeline"
        "${adb[@]}" shell -T "time $native/ld-musl-aarch64.so.1 $native/busybox sh -c $(shell_quote "$native_pipeline") sh $native/bc.in $native/bc.out" \
            > "$OUT/bc-$variant.native.stdout" 2> "$OUT/bc-$variant.native.time"
        if [[ $variant == full ]]; then grep -qx '465d8c01308d0863b6f5669e8a1c69fb  -' "$OUT/bc-full.native.stdout"; fi
        id=bc-$variant
        argv=$(jq -cn --args '$ARGS.positional' -- /bin/busybox sh -c "bb() { /bin/busybox \"\$@\"; }; $pipeline" sh /bc.in /bc.out)
        app_launch ui "$id" service "${options[@]}" --ez spool true --es argv "$argv"
        if ! app_wait "$id" 90; then
            pid=$("${adb[@]}" shell -T "pidof $pkg:linux")
            "${adb[@]}" shell -T "ps -T -p $pid -o PID,TID,NAME,S,WCHAN,TIME" > "$OUT/$id.threads-before" || true
            "${adb[@]}" shell -T "debuggerd -b $pid" > "$OUT/$id.stack" 2>&1 || true
            if ! app_wait "$id" 15; then
                "${adb[@]}" shell -T "ps -T -p $pid -o PID,TID,NAME,S,WCHAN,TIME" > "$OUT/$id.threads-after" || true
                "${adb[@]}" exec-out run-as "$pkg" cat "files/results/$id.stdout" > "$OUT/$id.stdout" || true
                exit 1
            fi
        fi
        fetch_spool "$id"
        check_result "$id" service 0
        cmp "$OUT/$id.stdout" "$OUT/$id.native.stdout"
    done
    exit 0
fi
stage_guest stage-suite service "$reference/testsuite.tar" /testsuite.tar 420
stage_guest stage-config service "$reference/busyboxconfig" /bin/.config 420
run_guest service-unpack-suite service normal /bin/busybox tar -xf /testsuite.tar
check_result service-unpack-suite service 0
suite='export ECHO=/bin/echo LC_ALL=C TZ=UTC SKIP_INTERNET_TESTS=1 bindir=/bin tsdir=/testsuite
cd /testsuite
exec /bin/busybox sh ./runtest'
argv=$(jq -cn --args '$ARGS.positional' -- /bin/busybox sh -c "$suite")
APP_TIMEOUT=900
# Keep an activity visible for this workload; the separate screen-off FGS
# case is not exercised here. A cached app cannot always promote a bound FGS.
app_launch ui service-suite service "${options[@]}" --ez spool true --es argv "$argv"
if ! app_wait service-suite "$APP_TIMEOUT"; then
    for stream in stdout stderr; do
        "${adb[@]}" exec-out run-as "$pkg" cat "files/results/service-suite.$stream" > "$OUT/service-suite.$stream" || true
    done
    app_pids > "$OUT/service-suite.pids"
    "${adb[@]}" shell -T "dumpsys activity exit-info $pkg" > "$OUT/service-suite.exits" || true
    exit 1
fi
fetch_spool service-suite
check_result service-suite service 256
awk '/^FAIL: /' "$OUT/service-suite.stdout" | LC_ALL=C sort -u > "$OUT/service-suite.fail"
grep -q '^PASS:' "$OUT/service-suite.stdout"
diff -u "$reference/native.fail" "$OUT/service-suite.fail" > "$OUT/service-suite.diff" || {
    diff -u "$reference/native.fail" "$OUT/service-suite.fail"; exit 1;
}
