# Measure install/removal pairs on one persistent app instance.
step7_reference=${EMU_STEP7_REFERENCE:-build/step7/mac-matched-groups/run.2Cue5M}
host=service
store=files/writable-service
EMU_VISIBLE=1
APP_TIMEOUT=90
stage_guest cycle-stage "$host" "$step7_reference/stage.tar" /step7-stage.tar 420
run_guest cycle-unpack "$host" normal /bin/busybox sh -ec 'tar -xf /step7-stage.tar && rm /step7-stage.tar'
check_result cycle-unpack "$host" 0
instance=$(jq -r .pid "$OUT/cycle-unpack.json")
store_sizes() {
    "${adb[@]}" shell -T "run-as $pkg sh -ec $(shell_quote "
        du -sk $store | cut -f1
        du -sk $store/obj | cut -f1
        find $store/obj -type f | wc -l
        wc -c < $store/meta/journal
        find $store/obj -type f -exec stat -c %s {} + | awk '{ total += \$1 } END { print total+0 }'
    ")" | awk '{$1=$1; print}' | paste -s -d ' ' -
}
printf 'cycle\tpool_used_bytes\tpool_peak_bytes\tstore_KiB\tobjects_KiB\tobject_count\tjournal_bytes\tobject_payload_bytes\tapk_log_bytes\n' > "$OUT/cycles.tsv"
count=${EMU_CYCLE_COUNT:-100}
[[ $count =~ ^[1-9][0-9]*$ ]]
for ((i=0; i<=count; i++)); do
    id=cycle-$i
    run_guest "$id" "$host" normal /bin/busybox sh -ec '
        apk() { /sbin/apk --repositories-file /step7/repositories --no-network "$@"; }
        if [ "$1" != 0 ]; then
            apk add python3 git curl >&2
            apk info -e python3 git curl >&2
            apk del python3 git curl >&2
            for package in python3 git curl; do
                if apk info -e "$package"; then exit 51; fi
            done
        fi
        if [ -f /var/log/apk.log ]; then
            wc -c < /var/log/apk.log
            # Keep the intentional APK log append separate from orphan growth.
            : > /var/log/apk.log
        else echo 0; fi
        sync
    ' sh "$i"
    check_result "$id" "$host" 0
    app_run "$id-pool" "$host" "${options[@]}" --es op pool
    check_result "$id-pool" "$host" null
    jq -e --argjson pid "$instance" '.pid == $pid and (.open_ns | not)' "$OUT/$id-pool.json" >/dev/null
    read -r pool peak < <(jq -r '[.pool_bytes,.pool_peak_bytes] | @tsv' "$OUT/$id-pool.json")
    read -r store_kib objects_kib objects journal payload < <(store_sizes)
    log=$(awk '{ print $1 }' "$OUT/$id.stdout")
    printf '%d\t%d\t%d\t%d\t%d\t%d\t%d\t%d\t%d\n' "$i" "$pool" "$peak" "$store_kib" "$objects_kib" "$objects" "$journal" "$payload" "$log" >> "$OUT/cycles.tsv"
    if (( i == 1 )); then
        baseline_objects=$objects baseline_payload=$payload
    elif (( i > 1 )); then
        if (( objects != baseline_objects || payload != baseline_payload )); then
            printf 'Object store drifted after cycle 1: %d/%d files, %d/%d bytes at cycle %d\n' \
                "$objects" "$baseline_objects" "$payload" "$baseline_payload" "$i" >&2
            exit 1
        fi
    fi
    if (( i % 10 == 0 )); then tail -1 "$OUT/cycles.tsv"; fi
    if (( peak >= ram_bytes / 4096 * 4096 )); then
        printf 'Frame pool reached capacity at cycle %d\n' "$i" >&2
        exit 1
    fi
done
app_run cycles-close "$host" --es op close
check_result cycles-close "$host" null
store_sizes > "$OUT/after-close-sizes.txt"
