# Sourced after both StoreFs bootstraps by the emulator driver.
make build/step5-stress build/step5-threads > "$OUT/stress-build.log" 2>&1
# The emulator runs 30 s per arm; the S24 runs the full ten minutes.
stress_seconds=${DEVICE_STRESS_SECONDS:-30}
stress_native=${DEVICE_NATIVE_PREFIX:-/data/local/tmp/pi-emu-}
[[ $stress_seconds =~ ^[1-9][0-9]*$ ]]
for name in step5-stress step5-threads; do
    "${adb[@]}" push "build/$name" "$stress_native$name" > /dev/null
    "${adb[@]}" shell -T "chmod 755 $stress_native$name"
done
"${adb[@]}" shell -T "time ${stress_native}step5-threads" > "$OUT/native-threads.stdout" 2> "$OUT/native-threads.time"
# The native arm gives a rate; it need not load the device as long as the guest arm.
"${adb[@]}" shell -T "time ${stress_native}step5-stress ${DEVICE_STRESS_NATIVE_SECONDS:-$stress_seconds}" > "$OUT/native-stress.stdout" 2> "$OUT/native-stress.time"
grep -Eq '^increments=[0-9]+ maps=[0-9]+ forks=[0-9]+$' "$OUT/native-stress.stdout"
EMU_VISIBLE=1
APP_TIMEOUT=$((stress_seconds + 90))
for host in ${DEVICE_STRESS_HOSTS:-in service}; do
    for name in step5-stress step5-threads; do
        stage_guest "$host-$name-stage" "$host" "build/$name" "/$name" 493
    done
    run_guest "$host-threads" "$host" normal /step5-threads
    check_result "$host-threads" "$host" 0
    cmp "$OUT/native-threads.stdout" "$OUT/$host-threads.stdout"
    EMU_PROFILE=$host-stress
    APP_WAIT_INTERVAL=2 run_guest "$host-stress" "$host" normal /step5-stress "$stress_seconds"
    check_result "$host-stress" "$host" 0
    grep -Eq '^increments=[0-9]+ maps=[0-9]+ forks=[0-9]+$' "$OUT/$host-stress.stdout"
    app_run "$host-pool" "$host" "${options[@]}" --es profile "$EMU_PROFILE" --es op pool --ez audit true
    check_result "$host-pool" "$host" null
    # The audit checks every reference; what stays is the root frame and,
    # now that Android has the vDSO, the vvar page.
    jq -e '.pool_bytes == 8192 and .pool_peak_bytes > .pool_bytes' "$OUT/$host-pool.json"
    app_run "$host-stress-close" "$host" --es op close
    check_result "$host-stress-close" "$host" null
    for profile_stream in wall mem; do
        "${adb[@]}" exec-out run-as "$pkg" cat "files/results/$EMU_PROFILE.$profile_stream.tsv" > "$OUT/$EMU_PROFILE.$profile_stream.tsv"
    done
    python3 scripts/step7-memory.py "$OUT/$EMU_PROFILE.mem.tsv" > "$OUT/$EMU_PROFILE.memory.json"
    grep -E '^(wall|kernel_contended_wait_sum|mm_drain_sum|mm_revocation_sum)' "$OUT/$EMU_PROFILE.wall.tsv"
    unset EMU_PROFILE
done
