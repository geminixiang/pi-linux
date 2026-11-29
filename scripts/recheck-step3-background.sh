#!/usr/bin/env bash
# This driver never starts an Activity, wakes the phone, or sends trim requests.
set -euo pipefail
cd "$(dirname "$0")/.."
SERIAL=${1:?pass S24 adb serial}
OUT=${2:?pass a fresh local evidence directory}
phase=${3:?pass prepare, calibrate, or run}
source scripts/s24-host.sh
is_s24 "$SERIAL" || exit 2
source scripts/step3-device.sh
archive=${ALPINE_ARCHIVE:-/tmp/pi-linux-design-work/alpine-minirootfs-3.24.4-aarch64.tar.gz}

wakefulness() {
    "${adb[@]}" shell -T 'dumpsys power | awk -F= "/^[[:space:]]*mWakefulness=/{if (!seen++) print \$2}"'
}

launch() {
    local id=$1 host=$2 loops=$3 component
    [[ $id =~ ^[A-Za-z0-9_-]+$ && $loops =~ ^[1-9][0-9]*$ && ${#loops} -le 8 ]] || return 2
    case $host in
    in) component=LocalForeground ;;
    service) component=LinuxService ;;
    *) return 2 ;;
    esac
    "${adb[@]}" shell -T "am start-foreground-service -n $pkg/.$component --ez host_owned_background true --es id $id --ei loops $loops" > "$OUT/$id.launch.txt"
}

copy_file() {
    local file=$1
    # adb exec-out can merge a remote cat error into stdout without a nonzero status.
    if "${adb[@]}" shell -T "run-as $pkg cat files/background/$file" > "$OUT/$file.incoming" 2>/dev/null &&
       jq -es 'length > 0 and all(.[]; type == "object")' "$OUT/$file.incoming" >/dev/null 2>&1; then
        mv "$OUT/$file.incoming" "$OUT/$file"
        return 0
    fi
    rm -f "$OUT/$file.incoming"
    return 1
}

observe() {
    local id=$1 seconds=$2 label=$3 deadline=$((SECONDS + $2)) gone=0 host_pid= live= state=
    while :; do
        copy_file "$id.heartbeat.jsonl" || true
        if [[ -z $host_pid && -s $OUT/$id.heartbeat.jsonl ]]; then
            host_pid=$(jq -r 'select(.event == "start") | .pid' "$OUT/$id.heartbeat.jsonl")
        fi
        state=$(wakefulness || true)
        live=$("${adb[@]}" shell -T "for name in $pkg $pkg:linux; do
            for p in \$(pidof \"\$name\"); do
                printf '%s %s ' \"\$name\" \"\$p\"
                run-as $pkg cat /proc/\"\$p\"/oom_score_adj 2>/dev/null || echo '?'
            done
        done") || live=unavailable
        { date -u '+%FT%TZ'; printf 'wakefulness=%s\n%s\n' "$state" "$live"; } >> "$OUT/$id.timeline.txt"
        if copy_file "$id.json"; then printf 'result\n' > "$OUT/$id.outcome.txt"; break; fi
        if [[ $label == screen-on && $state != Awake ]]; then
            printf 'screen changed during calibration: %s\n' "$state" > "$OUT/$id.outcome.txt"
            break
        fi
        if [[ -n $host_pid && -n $state && $live != unavailable ]]; then
            if grep -qE "^[^ ]+ $host_pid " <<< "$live"; then gone=0; else gone=$((gone + 1)); fi
            if (( gone >= 2 )); then printf 'host disappeared\n' > "$OUT/$id.outcome.txt"; break; fi
        fi
        if (( SECONDS >= deadline )); then printf 'no result within %s s\n' "$seconds" > "$OUT/$id.outcome.txt"; break; fi
        sleep "$([[ $label == screen-on ]] && echo 3 || echo 15)"
    done
    # This is the raw ApplicationExitInfo history without reviving either app process.
    # Capture it before a later force-stop can add an unrelated exit record.
    "${adb[@]}" shell -T "dumpsys activity exit-info $pkg" > "$OUT/$id.exit-info.txt"
    "${adb[@]}" shell -T "pidof $pkg; pidof $pkg:linux; true" > "$OUT/$id.final-pids.txt"
}

case $phase in
prepare)
    make check > "$OUT/make-check-prepare.log" 2>&1
    scripts/build-step3-app.sh "$archive" > "$OUT/build.log" 2>&1
    scripts/build-step3-fixtures.sh
    "${adb[@]}" install -r build/step3-app/embedded.apk > "$OUT/install-apk.txt"
    "${adb[@]}" shell -T "pm clear $pkg" > "$OUT/clear.txt"
    grep -qx Success "$OUT/clear.txt"
    app_run bg-prepare in --es op install
    jq -e '.rc == 0 and .install_source == "asset"' "$OUT/bg-prepare.json" >/dev/null
    app_stage build/step3-guest files/rootfs/step3/guest
    launch bg-smoke service 2000
    observe bg-smoke 25 smoke
    jq -e --arg process "$pkg:linux" '.process == $process and .rc == 0 and .status == 0 and
        .guest_cpu_ns > 0 and (.end.elapsed_ns - .start.elapsed_ns) >= .guest_cpu_ns' "$OUT/bg-smoke.json" >/dev/null
    "${adb[@]}" shell -T "am force-stop $pkg"
    ;;
calibrate)
    [[ $(wakefulness) == Awake ]] || { echo 'S24 screen is not awake; calibration not started' >&2; exit 2; }
    [[ ! -e $OUT/loops.txt ]] || { echo 'calibration already recorded' >&2; exit 2; }
    id=cal-$(date -u +%Y%m%dT%H%M%S)
    launch "$id" in 80000
    observe "$id" 120 screen-on
    if ! jq -e '.rc == 0 and .status == 0 and .guest_cpu_ns > 0 and .start.interactive and .end.interactive' "$OUT/$id.json" >/dev/null ||
       grep -qE '^wakefulness=(Asleep|Dozing|Dreaming)' "$OUT/$id.timeline.txt"; then
        "${adb[@]}" shell -T "am force-stop $pkg"
        echo 'no valid screen-on calibration' >&2
        exit 1
    fi
    jq -r '((.loops_million * 180000000000 / .guest_cpu_ns) | round)' "$OUT/$id.json" | tee "$OUT/loops.txt"
    printf '%s\n' "$id" > "$OUT/calibration-id.txt"
    ;;
run)
    if [[ $# -ge 4 ]]; then
        loops=$4
        [[ $loops =~ ^[1-9][0-9]{0,6}$ ]] || exit 2
        printf '%s\n' "$loops" > "$OUT/loops.txt"
    else
        [[ -r $OUT/loops.txt ]] || { echo 'pass a fixed loop count or calibrate the workload first' >&2; exit 2; }
        loops=$(<"$OUT/loops.txt")
    fi
    state=$(wakefulness)
    [[ $state == Dozing || $state == Asleep ]] || { echo 'S24 is not screen-off; no trials started' >&2; exit 2; }
    cleanup() {
        "${adb[@]}" uninstall "$pkg" > "$OUT/uninstall.txt" 2>&1 || true
        if grep -qx Success "$OUT/uninstall.txt"; then echo 'S24 test app uninstalled'; else echo 'uninstall not confirmed' >&2; fi
    }
    trap cleanup EXIT
    trap 'exit 130' INT
    trap 'exit 143' TERM
    for trial in in-1 service-1 in-2 service-2; do
        host=${trial%-*}
        state=$(wakefulness)
        [[ $state == Dozing || $state == Asleep ]] || { echo "screen not off before $trial" >&2; exit 2; }
        "${adb[@]}" shell -T "am force-stop $pkg"
        "${adb[@]}" shell -T "dumpsys activity exit-info $pkg" > "$OUT/$trial.before-exit-info.txt"
        if [[ $host == service ]]; then
            "${adb[@]}" shell -T "am broadcast --include-stopped-packages --receiver-foreground -n $pkg/.HeadlessReceiver --ez record_main_pid true" > "$OUT/$trial.main-launch.txt"
        fi
        launch "$trial" "$host" "$loops"
        observe "$trial" 1800 screen-off
        printf '%s %s\n' "$trial" "$(<"$OUT/$trial.outcome.txt")"
    done
    ;;
*) exit 2 ;;
esac
