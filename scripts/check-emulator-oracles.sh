# Sourced by check-step4-emulator.sh after APK install. These calls have no
# guest filesystem dependency; JNI runs the same fixtures as make check.
for op in shared t1; do
    for host in in service; do
        id=$host-$op
        app_launch ui "$id" "$host" --es op "$op" --ez spool true
        if ! app_wait "$id" "${DEVICE_ORACLE_TIMEOUT:-45}"; then
            "${adb[@]}" exec-out run-as "$pkg" cat "files/results/$id.stdout" > "$OUT/$id.stdout" || true
            "${adb[@]}" shell -T "dumpsys activity exit-info $pkg" > "$OUT/$id.exits" || true
            exit 1
        fi
        fetch_spool "$id"
        check_result "$id" "$host" null
        case $op in
            shared) grep -E '^xlat (dual view|publication)' "$OUT/$id.stdout" ;;
            t1) grep '^T1 ' "$OUT/$id.stdout" ;;
        esac
    done
done
