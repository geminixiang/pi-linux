#!/usr/bin/env bash
# Observe screen state; never change it or manipulate another app.
set -euo pipefail
cd "$(dirname "$0")/.."
SERIAL=${1:?pass S24 adb serial}
OUT=${2:?pass local evidence directory}
host=${3:?pass in or service}
pressure=${4:-normal}
source scripts/s24-host.sh
is_s24 "$SERIAL" && [[ $host == in || $host == service ]] || exit 2
[[ $pressure == normal || $pressure == trim ]] || exit 2
source scripts/step3-device.sh
id=$host-background-$pressure
"${adb[@]}" shell -T "am force-stop $pkg"
scripts/build-step3-fixtures.sh
app_stage build/step3-guest files/rootfs/step3/guest
sample_loops=${STEP3_CAL_MLOOPS:-2000}
for i in 1 2 3 4 5; do
    app_run "$id-cal-$i" "$host" \
        --es argv "[\"/step3/guest\",\"0\",\"$sample_loops\"]"
done
loops=$(python3 - "$OUT" "$id" "$sample_loops" <<'PY'
import json, pathlib, statistics, sys
out, name, n = sys.argv[1:]
results = [json.loads((pathlib.Path(out) / f'{name}-cal-{i}.json').read_text()) for i in range(1, 6)]
assert all(r['rc'] == 0 and r['status'] == 0 and r['stdout_bytes'] == 5 for r in results), results
median = statistics.median(r['elapsed_ns'] for r in results)
print(max(1, min(10_000_000, round(int(n) * 600_000_000_000 / median))))
PY
)
printf 'calibration_loops=%s\ntarget_million_loops=%s\n' "$sample_loops" "$loops" > "$OUT/$id.plan"
app_start_long "$id" "$host" --es argv "[\"/step3/guest\",\"0\",\"$loops\"]"
end=$((SECONDS + 1800))
while (( SECONDS <= end )); do
    {
        date -u '+%FT%TZ'
        "${adb[@]}" shell -T 'dumpsys power | grep -m 1 "mWakefulness="' || true
        "${adb[@]}" shell -T "for name in $pkg $pkg:linux; do
            for pid in \$(pidof \"\$name\"); do
                printf '%s %s ' \"\$name\" \"\$pid\"
                run-as $pkg cat /proc/\"\$pid\"/oom_score_adj
            done
        done"
    } >> "$OUT/$id.oom" 2>&1 || true
    if [[ $pressure == trim ]]; then
        # A trim notification to this package is not system memory pressure.
        # Never trigger pressure by opening or manipulating other apps.
        {
            date -u '+%FT%TZ'
            "${adb[@]}" shell -T "am send-trim-memory $pkg RUNNING_CRITICAL"
            if [[ $host == service ]]; then
                "${adb[@]}" shell -T "am send-trim-memory $pkg:linux RUNNING_CRITICAL"
            fi
        } >> "$OUT/$id.trim" 2>&1 || true
    fi
    if app_wait "$id" 1 2>/dev/null; then
        jq -e '.rc == 0 and .status == 0 and .stdout_b64 == "ZG9uZQo=" and .stderr_bytes == 0' \
            "$OUT/$id.json" >/dev/null
        exit
    fi
    sleep 15
done
printf 'No result within the 30-minute observation window\n' > "$OUT/$id.missing"
exit 1
