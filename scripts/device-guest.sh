# Sourced after step3-device.sh, with the APK installed and $OUT/device.txt
# written. Guest commands, staging and result checks shared by the emulator
# and S24 drivers.
mem_kib=$(awk '/^MemTotal:/ { print $2 }' "$OUT/device.txt")
ram_bytes=$((mem_kib * 1024 / 8))
printf 'ram_bytes=%d\n' "$ram_bytes" | tee "$OUT/pool.txt"
options=(--es cache dual --ez writable true --ez guard true --el ram_bytes "$ram_bytes")
check_result() {
    local id=$1 host=$2 status=$3
    jq -e --arg host "$host" --argjson status "$status" '
        .rc == 0 and .status == $status and .pid != null and
        (if $host == "in" then .pid == .ui_pid else .pid != .ui_pid end)' "$OUT/$id.json" >/dev/null || {
        jq . "$OUT/$id.json"; return 1;
    }
}
fetch_spool() {
    local id=$1 stream
    for stream in stdout stderr; do
        "${adb[@]}" exec-out run-as "$pkg" cat "files/results/$id.$stream" > "$OUT/$id.$stream"
        test "$(wc -c < "$OUT/$id.$stream" | tr -d ' ')" = "$(jq -r ".${stream}_bytes" "$OUT/$id.json")"
    done
}
run_guest() {
    local id=$1 host=$2 extras=$3; shift 3
    local argv
    argv=$(jq -cn --args '$ARGS.positional' -- "$@")
    case $extras in
        raw) set -- --ez raw true ;;
        network) set -- --ez network true ;;
        normal) set -- ;;
        *) return 2 ;;
    esac
    if [[ -n ${EMU_PROFILE:-} ]]; then set -- "$@" --es profile "$EMU_PROFILE"; fi
    if [[ -n ${EMU_PROFILE_SUMMARY:-} ]]; then set -- "$@" --ez profile_summary true; fi
    if [[ ${EMU_VISIBLE:-0} == 1 ]]; then
        app_run_ui "$id" "$host" "${options[@]}" "$@" --ez spool true --es argv "$argv"
    else
        app_run "$id" "$host" "${options[@]}" "$@" --ez spool true --es argv "$argv"
    fi
    fetch_spool "$id"
}
stage_guest() {
    local id=$1 host=$2 input=$3 dest=$4 mode=$5
    if [[ -n ${DEVICE_STAGE_DIR:-} ]]; then
        # Over a slow link adb push is several times faster than a shell pipe.
        "${adb[@]}" push "$input" "$DEVICE_STAGE_DIR/$id" > /dev/null
        "${adb[@]}" shell -T "chmod 644 $DEVICE_STAGE_DIR/$id && run-as $pkg sh -c 'mkdir -p files/inputs && cp $DEVICE_STAGE_DIR/$id files/inputs/$id' && rm $DEVICE_STAGE_DIR/$id"
    else
        "${adb[@]}" shell -T "run-as $pkg sh -c 'mkdir -p files/inputs && cat > files/inputs/$id'" < "$input"
    fi
    app_run "$id" "$host" "${options[@]}" --es op stage --es source "$id" --es dest "$dest" --ei mode "$mode"
    check_result "$id" "$host" null
}
# Seed BusyBox, musl and the archive through the C ABI, unpack with guest tar,
# then compare the raw store with the VM manifest and reopen for apk.
device_bootstrap() {
    local host id arg
    for host; do
        id=$host-bootstrap
        APP_TIMEOUT=90 app_run "$id" "$host" "${options[@]}" --es op bootstrap --ez spool true
        fetch_spool "$id"
        check_result "$id" "$host" null
        run_guest "$host-tree" "$host" raw /bin/busybox tar -cf - .
        check_result "$host-tree" "$host" 0
        python3 scripts/step2a-tree-manifest.py "$OUT/$host-tree.stdout" > "$OUT/$host.tree"
        diff -u build/step4/install-check/run.WHzoG9/native.tree "$OUT/$host.tree" > "$OUT/$host.tree.diff"
        shasum -a 256 "$OUT/$host.tree"
        for arg in --version info; do
            id=$host-apk-${arg#--}
            # `apk info` also tries to refresh indexes when repositories are
            # configured; isolate the local package database check from the link.
            if [[ $arg == info ]]; then
                run_guest "$id" "$host" normal /sbin/apk --repositories-file /dev/null --no-network info
            else
                run_guest "$id" "$host" normal /sbin/apk "$arg"
            fi
            check_result "$id" "$host" 0
            cmp "build/step4/apk-vm/$arg.stdout" "$OUT/$id.stdout"
            test ! -s "$OUT/$id.stderr"
        done
    done
}
