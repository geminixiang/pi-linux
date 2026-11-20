# Sourced after StoreFs bootstraps. Compare BusyBox with the pinned native binary.
"${adb[@]}" shell -T 'mkdir -p /data/local/tmp/pi-step4-emulator'
for entry in bin/busybox lib/ld-musl-aarch64.so.1; do
    tar -xOzf "$archive" "./$entry" > "$OUT/${entry##*/}"
    "${adb[@]}" push "$OUT/${entry##*/}" /data/local/tmp/pi-step4-emulator/ > /dev/null
done
"${adb[@]}" shell -T 'chmod 755 /data/local/tmp/pi-step4-emulator/*'
native=/data/local/tmp/pi-step4-emulator
if [[ ${STEP4_FOCUS:-0} == 1 ]]; then
    source scripts/check-emulator-bc.sh
    return 0
fi
startup=$(<scripts/step2b-startup.sh)
for i in 1 2 3 4 5; do
    command="cd $native; time ./ld-musl-aarch64.so.1 ./busybox sh -c $(shell_quote "$startup") sh $native/busybox $native/ld-musl-aarch64.so.1"
    "${adb[@]}" shell -T "$command" > "$OUT/native-true-$i.stdout" 2> "$OUT/native-true-$i.time"
    test ! -s "$OUT/native-true-$i.stdout"
    APP_TIMEOUT=90 run_guest "service-true-$i" service normal /bin/busybox sh -c "$startup" sh /bin/busybox
    check_result "service-true-$i" service 0
    test ! -s "$OUT/service-true-$i.stdout" && test ! -s "$OUT/service-true-$i.stderr"
done

stage_guest stage-suite service "$reference/testsuite.tar" /testsuite.tar 420
stage_guest stage-config service "$reference/busyboxconfig" /bin/.config 420
run_guest service-unpack-suite service normal /bin/busybox tar -xf /testsuite.tar
check_result service-unpack-suite service 0
suite='export ECHO=/bin/echo LC_ALL=C TZ=UTC SKIP_INTERNET_TESTS=1 bindir=/bin tsdir=/testsuite
cd /testsuite
exec /bin/busybox sh ./runtest'
argv=$(jq -cn --args '$ARGS.positional' -- /bin/busybox sh -c "$suite")
APP_TIMEOUT=${EMU_SUITE_TIMEOUT:-2700}
# Keep an activity visible for this workload; the separate screen-off FGS
# case is not exercised here. A cached app cannot always promote a bound FGS.
app_launch ui service-suite service "${options[@]}" --ez spool true --es argv "$argv"
if ! APP_WAIT_INTERVAL=2 app_wait service-suite "$APP_TIMEOUT"; then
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
