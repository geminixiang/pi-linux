# Compare Python first/second spawn in a clean store and with the legacy audit.
step7_reference=${EMU_STEP7_REFERENCE:-build/step7/mac-matched-groups/run.2Cue5M}
host=service
APP_TIMEOUT=120
EMU_VISIBLE=1
stage_guest startup-stage "$host" "$step7_reference/stage.tar" /step7-stage.tar 420
run_guest startup-install "$host" normal /bin/busybox sh -ec '
    tar -xf /step7-stage.tar && rm /step7-stage.tar
    /sbin/apk --repositories-file /step7/repositories --no-network add python3 git curl
    rm -r /step7
'
check_result startup-install "$host" 0
app_run startup-installed-close "$host" --es op close
check_result startup-installed-close "$host" null
stamp=files/writable-service/meta/clean
printf 'variant\tpair\tstart\topen_ns\tspawn_ns\twait_ns\trun_ns\n' > "$OUT/startup.tsv"
for i in 1 2 3 4 5 profiled; do
    for variant in clean audit; do
        "${adb[@]}" shell -T "run-as $pkg test -f $stamp"
        # Android's run-as is test-only. Removing this stamp forces the same
        # object audit as a legacy StoreFs open, without changing any payload.
        if [[ $variant == audit ]]; then
            "${adb[@]}" shell -T "run-as $pkg rm $stamp"
        fi
        if [[ $i == profiled ]]; then EMU_PROFILE=startup-$variant; fi
        for run in cold second; do
            id=startup-$variant-$i-$run
            run_guest "$id" "$host" normal /usr/bin/python3 -c pass
            check_result "$id" "$host" 0
            test ! -s "$OUT/$id.stdout" && test ! -s "$OUT/$id.stderr"
            jq -r --arg v "$variant" --arg i "$i" --arg run "$run" \
                '[$v, $i, $run, (.open_ns // 0), .spawn_ns, .wait_ns, .run_ns] | @tsv' "$OUT/$id.json" | tee -a "$OUT/startup.tsv"
            if [[ $run == second ]]; then jq -e 'has("open_ns") | not' "$OUT/$id.json" >/dev/null; fi
        done
        app_run "startup-$variant-$i-close" "$host" --es op close
        check_result "startup-$variant-$i-close" "$host" null
        if [[ $i == profiled ]]; then
            for kind in wall mem; do
                "${adb[@]}" exec-out run-as "$pkg" cat "files/results/$EMU_PROFILE.$kind.tsv" > "$OUT/$EMU_PROFILE.$kind.tsv"
            done
            python3 scripts/step7-memory.py --host-page-bytes "${DEVICE_PAGE_BYTES:-16384}" "$OUT/$EMU_PROFILE.mem.tsv" > "$OUT/$EMU_PROFILE.memory.json"
            unset EMU_PROFILE
        fi
    done
done
