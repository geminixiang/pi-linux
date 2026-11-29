#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
SERIAL=${1:?pass S24 adb serial}
OUT=${2:?pass local evidence directory}
phase=${3:?pass install, latency, throughput, memory, limit, or containment}
source scripts/s24-host.sh
case $SERIAL:$phase in
    emulator-5554:containment|emulator-5554:limit) ;;
    *) is_s24 "$SERIAL" || exit 2 ;;
esac
source scripts/step3-device.sh
archive=${4:-/tmp/pi-linux-design-work/alpine-minirootfs-3.24.4-aarch64.tar.gz}
apks=${STEP3_APKS:-build/step3-app}
true_argv='["/bin/busybox","true"]'
valid() {
    python3 - "$OUT/$1.json" "${2:-0}" "${3:-0}" <<'PY'
import json, sys
r = json.load(open(sys.argv[1]))
assert r['rc'] == 0 and r['status'] == int(sys.argv[2]), r
assert r['stdout_bytes'] == int(sys.argv[3]) and r['stderr_bytes'] == 0, r
PY
}
snapshot() {
    "${adb[@]}" shell -T "dumpsys meminfo $pkg" > "$OUT/$1.meminfo"
    app_pids > "$OUT/$1.pids"
    # On the S24 a package query lists only main, not the colon-suffixed service.
    "${adb[@]}" shell -T "for pid in \$(pidof $pkg:linux); do dumpsys meminfo \$pid; done" \
        > "$OUT/$1.service-meminfo"
}
case $phase in
install)
    stat -f '%N %z' "$apks/embedded.apk" "$apks/download.apk" > "$OUT/apk-sizes.txt"
    for i in 1 2 3 4 5; do
        modes=(download embedded)
        if (( i % 2 == 0 )); then modes=(embedded download); fi
        for mode in "${modes[@]}"; do
            "${adb[@]}" install -r "$apks/$mode.apk" > "$OUT/$mode-$i.apk-install"
            "${adb[@]}" shell -T "pm clear $pkg" > "$OUT/$mode-$i.clear"
            if [[ $mode == download ]]; then
                # The stdin stream simulates delivery to app-private storage from the Mac.
                { time -p app_stage "$archive" files/rootfs.tar.gz; } 2> "$OUT/$mode-$i.stage-time"
            fi
            app_run "install-$mode-$i" in --es op install
            expected=asset
            if [[ $mode == download ]]; then expected=pushed; fi
            jq -e --arg source "$expected" '.rc == 0 and .install_source == $source and .open_ns >= 0 and .extract_ns >= 0' "$OUT/install-$mode-$i.json" >/dev/null
        done
    done
    ;;
latency)
    for i in 1 2 3 4 5; do
        hosts=(in service)
        if (( i % 2 == 0 )); then hosts=(service in); fi
        for host in "${hosts[@]}"; do
            "${adb[@]}" shell -T "am force-stop $pkg"
            app_run_ui "$host-cold-$i" "$host" --es argv "$true_argv"
            valid "$host-cold-$i"
            app_run "$host-warm-$i" "$host" --es argv "$true_argv"
            valid "$host-warm-$i"
            jq -es '.[0].pid == .[1].pid and .[0].ui_pid == .[1].ui_pid and
                (.[0] | has("open_ns")) and (.[1] | has("open_ns") | not)' \
                "$OUT/$host-cold-$i.json" "$OUT/$host-warm-$i.json" >/dev/null
        done
    done
    ;;
throughput)
    # File is created directly in the read-only guest mount by fixture setup, not by guest writes.
    "${adb[@]}" shell -T "run-as $pkg sh -c 'mkdir -p files/rootfs/step3 && dd if=/dev/zero of=files/rootfs/step3/data64 bs=1048576 count=64'" \
        > "$OUT/data64-stage.txt" 2>&1
    for host in in service; do
        app_run "$host-cat-prewarm" "$host" --es argv "$true_argv"
        valid "$host-cat-prewarm"
    done
    for i in 1 2 3 4 5; do
        hosts=(in service)
        if (( i % 2 == 0 )); then hosts=(service in); fi
        for host in "${hosts[@]}"; do
            id=$host-cat64-$i
            app_run "$id" "$host" --es argv '["/bin/busybox","cat","/step3/data64"]'
            valid "$id" 0 67108864
        done
    done
    ;;
memory)
    app_stage build/step3-guest files/rootfs/step3/guest
    for host in in service; do
        "${adb[@]}" shell -T "am force-stop $pkg"
        app_run "$host-idle-open" "$host" --es op open
        snapshot "$host-idle"
        id=$host-touch200
        app_start_long "$id" "$host" --es argv "[\"/step3/guest\",\"200\",\"${STEP3_HOLD_MLOOPS:-10000}\"]"
        for i in 1 2 3; do
            sleep 1
            snapshot "$id-$i"
        done
        app_wait "$id" 60
        valid "$id" 0 5
    done
    ;;
limit)
    app_stage build/step3-guest files/rootfs/step3/guest
    for host in in service; do
        "${adb[@]}" shell -T "am force-stop $pkg"
        if is_s24 "$SERIAL"; then
            "${adb[@]}" shell -T 'grep ^MemAvailable: /proc/meminfo' | tee "$OUT/$host-limit-start-ram.txt" |
                awk '$2 >= 1572864 {ok=1} END {exit !ok}'
        fi
        for mib in 512 768 960 1008 1020 1021 1022 1023 1024; do
            id=$host-limit-$mib
            app_run "$id" "$host" --es argv "[\"/step3/guest\",\"$mib\",\"0\"]"
            app_pids > "$OUT/$id.pids"
            jq -ce 'select(.rc == 0 and ((.status == 0 and .stdout_b64 == "ZG9uZQo=") or .status == 9)) |
                {id,pid,ui_pid,status,rc,error}' "$OUT/$id.json"
        done
    done
    ;;
containment)
    for host in in service; do
        for spec in panic:false wild:true wild:false; do
            op=${spec%:*}; guard=${spec#*:}
            for i in 1 2 3 4 5; do
                id=$host-$op-$guard-$i
                "${adb[@]}" shell -T "am force-stop $pkg"
                app_run "$id-before" "$host" --es argv "$true_argv" --ez guard "$guard"
                valid "$id-before"
                app_start "$id" "$host" --es op "$op" --ez guard "$guard"
                if ! app_wait "$id" 3; then :; fi
                app_pids > "$OUT/$id.after-fault.pids"
                if [[ -s $OUT/$id.json ]]; then
                    app_run "$id-next" "$host" --es argv "$true_argv" --ez guard "$guard"
                    if jq -e '.rc != 0' "$OUT/$id-next.json" >/dev/null; then
                        app_run "$id-close" "$host" --es op close
                    fi
                fi
                app_run "$id-recover" "$host" --es argv "$true_argv" --ez guard "$guard"
                valid "$id-recover"
                "${adb[@]}" logcat -d -b crash -s DEBUG libc | grep -F "$pkg" > "$OUT/$id.crash" || true
            done
        done
    done
    ;;
*) printf 'unknown phase: %s\n' "$phase" >&2; exit 2 ;;
esac
