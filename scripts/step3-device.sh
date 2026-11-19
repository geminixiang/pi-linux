#!/usr/bin/env bash
# Source from a measurement driver after taking exclusive ownership of a device.
# Set SERIAL and OUT (local raw evidence directory) first.
: "${SERIAL:?set adb serial}" "${OUT:?set local evidence directory}"
[[ $SERIAL == 100.118.232.66:* || $SERIAL =~ ^emulator-[0-9]+$ ]] || return 2
adb=("${ANDROID_HOME:-$HOME/Library/Android/sdk}/platform-tools/adb" -s "$SERIAL")
pkg=dev.geminixiang.pilinux.test
mkdir -p "$OUT"

shell_quote() { local s=${1//\'/\'\\\'\'}; printf "'%s'" "$s"; }

app_start() {
    local id=$1 host=$2; shift 2
    [[ $id =~ ^[a-zA-Z0-9_-]{1,96}$ ]] || return 2
    local cmd="am start -W -n $pkg/.MainActivity --es id $id --es host"
    local arg
    for arg in "$host" "$@"; do cmd+=" $(shell_quote "$arg")"; done
    "${adb[@]}" shell -T "$cmd" >"$OUT/$id.start" 2>&1
}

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
        sleep 0.2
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
