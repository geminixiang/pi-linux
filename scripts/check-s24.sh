#!/usr/bin/env bash
# The S24 verification cases (docs/results.md), one phase per call. The phone
# is the user's own: this touches the test package and /data/local/tmp/pi-linux/s24
# and nothing else, changes no setting, and removes both in the cleanup phase.
set -euo pipefail
cd "$(dirname "$0")/.."
SERIAL=${1:?usage: check-s24.sh SERIAL ARCHIVE PHASE}
archive=${2:?usage: check-s24.sh SERIAL ARCHIVE PHASE}
phase=${3:?usage: check-s24.sh SERIAL ARCHIVE PHASE}
source scripts/s24-host.sh
is_s24 "$SERIAL" || { echo 'not the S24 serial' >&2; exit 2; }
[[ $phase =~ ^[a-z0-9-]+$ ]]
reference=${S24_SUITE_REFERENCE:-build/step4/followup/scoped/run.PXkkxI}
mkdir -p build/s24
OUT=$(mktemp -d "$PWD/build/s24/$phase.XXXXXX")
source scripts/step3-device.sh
printf 'Evidence: %s\n' "$OUT"
DEVICE_NATIVE_DIR=/data/local/tmp/pi-linux/s24
DEVICE_NATIVE_PREFIX=$DEVICE_NATIVE_DIR/
DEVICE_STAGE_DIR=$DEVICE_NATIVE_DIR
DEVICE_PAGE_BYTES=4096
DEVICE_STRESS_SECONDS=${S24_STRESS_SECONDS:-600}
# T1 forks the app process once per comparison: about 30 s in front, longer behind.
DEVICE_ORACLE_TIMEOUT=300

# Stop before the phone, the link or the Mac disk is in a state the run
# cannot recover from. Battery: the phone is lent on the charger; without
# power, stop at the floor instead of draining a phone in daily use.
s24_guard() {
    [[ $("${adb[@]}" get-state 2>/dev/null) == device ]] || { echo "adb: $SERIAL is not online" >&2; exit 3; }
    "${adb[@]}" shell -T 'dumpsys battery' > "$OUT/battery.txt"
    local level powered free
    level=$(awk '$1 == "level:" { print $2; exit }' "$OUT/battery.txt")
    powered=$(grep -cE '^  (AC|USB|Wireless) powered: true' "$OUT/battery.txt" || true)
    if (( powered == 0 && level < ${S24_BATTERY_FLOOR:-20} )); then
        echo "battery $level% and not charging: stop" >&2; exit 4
    fi
    free=$(df -k "$PWD" | awk 'NR == 2 { print $4 }')
    (( free >= 4 * 1024 * 1024 )) || { echo "Mac disk under 4 GiB free: stop" >&2; exit 5; }
    printf 'battery=%s%% powered=%s mac_free_KiB=%s\n' "$level" "$powered" "$free" | tee "$OUT/guard.txt"
}

# A visible activity only while the phone is awake, unlocked and showing the
# launcher (or a test activity): never on top of an app the user has open.
# Otherwise, or with S24_VISIBLE=0, every request runs as a foreground service.
device_route() {
    if [[ ${S24_VISIBLE:-auto} != 0 && $1 == ui ]] &&
            "${adb[@]}" shell -T 'dumpsys power; dumpsys window' 2>/dev/null | awk -v pkg="$pkg/" '
                /mWakefulness=Awake/ { awake = 1 } /isKeyguardShowing=false/ { open = 1 }
                /mCurrentFocus=/ && (index($0, "launcher") || index($0, pkg)) { free = 1 }
                END { exit !(awake && open && free) }'; then
        echo ui
    else
        echo fgs
    fi
}

s24_finish() {
    local status=$?
    # Only the test package's own log lines, and its exit records.
    uid=$("${adb[@]}" shell -T "dumpsys package $pkg" 2>/dev/null | awk -F'[= ]+' '/^[[:space:]]*(userId|appId)=/ { print $3; exit }')
    if [[ $uid =~ ^[0-9]+$ ]]; then "${adb[@]}" logcat -d --uid "$uid" 2>&1 | tail -4000 > "$OUT/app-logcat.txt" || true; fi
    "${adb[@]}" shell -T "dumpsys activity exit-info $pkg" > "$OUT/exit-info.txt" 2>&1 || true
    "${adb[@]}" shell -T "am stopservice $pkg/.LinuxService" > /dev/null 2>&1 || true
    # Leave the launcher in front if a test activity is still there.
    if "${adb[@]}" shell -T 'dumpsys window' 2>/dev/null | grep -q "mCurrentFocus=.*$pkg/"; then
        "${adb[@]}" shell -T 'input keyevent KEYCODE_HOME' || true
    fi
    printf 'phase=%s exit=%d\n' "$phase" "$status" | tee "$OUT/phase.txt"
}
trap s24_finish EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

s24_guard
if [[ $phase == install ]]; then
    printf '4b14c18f7e90a063b61462ea1462a5732c154bf6adad594974fe6487cd98a8de  %s\n' "$archive" | shasum -a 256 -c -
    # Whether cleanup uninstalls depends on what was there before this session.
    "${adb[@]}" shell -T "pm path --user 0 $pkg" > "$OUT/previous-apk.txt" 2>&1 || true
    [[ -f build/s24/previous-apk.txt ]] || cp "$OUT/previous-apk.txt" build/s24/previous-apk.txt
    scripts/build-step3-app.sh "$archive" > "$OUT/apk-build.log" 2>&1
    shasum -a 256 build/step3-app/embedded.apk | tee "$OUT/apk-sha256.txt"
    git rev-parse HEAD > "$OUT/commit.txt"; git status --short >> "$OUT/commit.txt"
    "${adb[@]}" install --user 0 -r build/step3-app/embedded.apk | tee "$OUT/install-apk.txt"
    "${adb[@]}" shell -T "mkdir -p $DEVICE_NATIVE_DIR"
    exit 0
fi
if [[ $phase == cleanup ]]; then
    "${adb[@]}" shell -T "rm -rf $DEVICE_NATIVE_DIR; ls -la /data/local/tmp/pi-linux" | tee "$OUT/native-left.txt"
    if grep -q '^package:' build/s24/previous-apk.txt; then
        "${adb[@]}" shell -T "pm clear $pkg" | tee "$OUT/clear.txt"
    else
        "${adb[@]}" uninstall "$pkg" | tee "$OUT/uninstall.txt"
    fi
    exit 0
fi

"${adb[@]}" shell -T 'getprop ro.build.fingerprint; getprop ro.build.version.sdk; uname -m; getconf PAGE_SIZE; head -3 /proc/meminfo' | tee "$OUT/device.txt"
[[ $("${adb[@]}" shell -T getconf PAGE_SIZE) == "$DEVICE_PAGE_BYTES" ]]
shasum -a 256 build/step3-app/embedded.apk > "$OUT/apk-sha256.txt"
source scripts/device-guest.sh
# Every phase starts from this package's own empty data directory.
s24_fresh() {
    "${adb[@]}" shell -T "pm clear $pkg" > "$OUT/clear.txt"
    grep -qx Success "$OUT/clear.txt"
    s24_hold
    if (( $# )); then device_bootstrap "$@"; fi
}
# Between two commands both processes are cached, and this phone kills cached
# processes for memory within seconds while the user has apps open (exit
# records: LOW_MEMORY). An open instance would go with them, so :linux stays
# a foreground service for the whole phase.
s24_hold() {
    "${adb[@]}" shell -T "am start-foreground-service -n $pkg/.LinuxService" > "$OUT/hold.txt" 2>&1
}

case $phase in
    oracles) s24_fresh; source scripts/check-emulator-oracles.sh; source scripts/check-s24-counter.sh ;;
    caps) s24_fresh in service; source scripts/check-s24-caps.sh ;;
    bootstrap) s24_fresh in service ;;
    busybox) s24_fresh service; source scripts/check-emulator-busybox.sh ;;
    bc) s24_fresh service; STEP4_FOCUS=1; source scripts/check-emulator-busybox.sh ;;
    stress) s24_fresh in service; source scripts/check-emulator-stress.sh ;;
    network) s24_fresh in service; source scripts/check-emulator-network.sh; source scripts/check-s24-crypto.sh ;;
    step7) s24_fresh service; source scripts/check-emulator-step7.sh ;;
    kill) s24_fresh service; source scripts/check-emulator-kill.sh ;;
    cycles) s24_fresh service; source scripts/check-emulator-cycles.sh ;;
    startup) s24_fresh service; source scripts/check-emulator-startup.sh ;;
    step8)
        # S24_STEP8_HOST: in (the app process) or service (:linux, the default).
        # S24_STEP8_KEEP=1 stages that host's store next to one staged before.
        if [[ ${S24_STEP8_STAGED:-0} == 1 ]]; then
            # Results of an earlier call would answer for this one's ids.
            "${adb[@]}" shell -T "am force-stop $pkg; run-as $pkg rm -rf files/results"
            s24_hold
        elif [[ ${S24_STEP8_KEEP:-0} == 1 ]]; then
            "${adb[@]}" shell -T "am force-stop $pkg; run-as $pkg rm -rf files/results"
            s24_hold
            device_bootstrap "${S24_STEP8_HOST:-service}"
        else
            s24_fresh "${S24_STEP8_HOST:-service}"
        fi
        source scripts/check-s24-step8.sh ;;
    sched) s24_fresh in service; source scripts/check-s24-sched.sh ;;
    # One command in the :linux store the previous phase left, for a diagnosis.
    # S24_RUN_SH is the shell text, S24_RUN_FILE an optional file staged as /diag.
    run)
        "${adb[@]}" shell -T "am force-stop $pkg; run-as $pkg rm -rf files/results"
        s24_hold
        if [[ -n ${S24_RUN_FILE:-} ]]; then stage_guest run-stage service "$S24_RUN_FILE" /diag 420; fi
        APP_TIMEOUT=${S24_RUN_TIMEOUT:-120} EMU_VISIBLE=1 run_guest run service normal /bin/sh -c "${S24_RUN_SH:?}"
        jq -c '{status, run_ns}' "$OUT/run.json"; cat "$OUT/run.stdout"; tail -5 "$OUT/run.stderr" ;;
    screenoff) s24_fresh; source scripts/check-s24-screenoff.sh ;;
    *) echo "unknown phase: $phase" >&2; exit 2 ;;
esac
