#!/usr/bin/env bash
# Source from a measurement driver after taking exclusive ownership of a device.
# Set SERIAL and OUT (local raw evidence directory) first.
: "${SERIAL:?set adb serial}" "${OUT:?set local evidence directory}"
source scripts/s24-host.sh
is_s24 "$SERIAL" || [[ $SERIAL =~ ^emulator-[0-9]+$ ]] || return 2
adb=("${ANDROID_HOME:-$HOME/Library/Android/sdk}/platform-tools/adb" -s "$SERIAL")
pkg=dev.geminixiang.pilinux.test
mkdir -p "$OUT"

shell_quote() { local s=${1//\'/\'\\\'\'}; printf "'%s'" "$s"; }

app_launch() {
    local route=$1 id=$2 host=$3; shift 3
    [[ $id =~ ^[a-zA-Z0-9_-]{1,96}$ && ( $host == in || $host == service ) ]] || return 2
    # A driver may replace the route a phase asked for (the S24 driver starts
    # a foreground service when the phone is locked or must stay untouched).
    if declare -F device_route > /dev/null; then route=$(device_route "$route"); fi
    local cmd arg
    case $route in
        ui) cmd="am start -W -n $pkg/.MainActivity" ;;
        # Main runs the request as a foreground service; no activity, no broadcast deadline.
        fgs) cmd="am start-foreground-service -n $pkg/.LocalForeground" ;;
        headless) cmd="am broadcast --include-stopped-packages --receiver-foreground -a $pkg.RUN -n $pkg/.HeadlessReceiver" ;;
        long)
            if [[ $host == in ]]; then
                cmd="am start-foreground-service -n $pkg/.LocalForeground"
            else
                "${adb[@]}" shell -T "am start-foreground-service -n $pkg/.LinuxService" >"$OUT/$id.foreground" 2>&1
                cmd="am broadcast --include-stopped-packages -a $pkg.RUN -n $pkg/.HeadlessReceiver"
            fi
            ;;
        *) return 2 ;;
    esac
    for arg in --es id "$id" --es host "$host" "$@"; do cmd+=" $(shell_quote "$arg")"; done
    if [[ $route == long ]]; then cmd+=' --ez foreground true'; fi
    "${adb[@]}" shell -T "$cmd" >"$OUT/$id.start" 2>&1
}

app_start() { app_launch headless "$@"; }
app_start_long() { app_launch long "$@"; }
app_run_ui() { app_launch ui "$@" && app_wait "$1" "${APP_TIMEOUT:-30}"; }

app_wait() {
    local id=$1 seconds=${2:-30} deadline=$((SECONDS + ${2:-30}))
    while (( SECONDS <= deadline )); do
        if "${adb[@]}" exec-out run-as "$pkg" cat "files/results/$id.json" \
                >"$OUT/$id.partial" 2>"$OUT/$id.wait-error" &&
                python3 -c 'import json,sys; assert json.load(open(sys.argv[1]))["id"] == sys.argv[2]' \
                    "$OUT/$id.partial" "$id" 2>/dev/null; then
            mv "$OUT/$id.partial" "$OUT/$id.json"
            return 0
        fi
        sleep "${APP_WAIT_INTERVAL:-0.2}"
    done
    printf 'No result for %s after %s s\n' "$id" "$seconds" >&2
    return 1
}

app_run() {
    app_start "$@" && app_wait "$1" "${APP_TIMEOUT:-30}"
}

app_stage() {
    local input=$1 dest=$2
    [[ $dest =~ ^files/(rootfs[.]tar[.]gz|rootfs/step3/[a-z0-9_-]+)$ ]] || return 2
    "${adb[@]}" shell -T "run-as $pkg sh -c 'mkdir -p ${dest%/*} && cat > $dest'" <"$input"
}

app_pids() {
    "${adb[@]}" shell -T "pidof $pkg; pidof $pkg:linux" || true
}
