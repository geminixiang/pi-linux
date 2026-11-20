# Isolate the first large pipeline from the unmodified BusyBox suite.
{ printf '\n'; awk 'NR>=284 && NR<=295 { if (NR==295) sub(/.$/, ""); print }' "$reference/testsuite/bc.tests"; } > "$OUT/bc.in"
bound=${BC_PROFILE_BOUND:-4096}
[[ $bound =~ ^[1-9][0-9]*$ ]]
awk -v bound="$bound" '{gsub(/65536/,bound);print}' "$OUT/bc.in" > "$OUT/bc-reduced.in"
pipeline='data=$(bb cat "$1"); bb echo -ne "$data" | eval "bc 2>&1 | bc 2>&1 | md5sum 2>&1" > "$2"; bb cat "$2"'
host=service
EMU_VISIBLE=1
APP_TIMEOUT=${BC_PROFILE_TIMEOUT:-2400}
for variant in ${BC_VARIANTS:-reduced full}; do
    case $variant in
        full) input=bc.in ;;
        reduced) input=bc-reduced.in ;;
        *) return 2 ;;
    esac
    stage_guest "stage-bc-$variant" "$host" "$OUT/$input" /bc.in 420
    "${adb[@]}" push "$OUT/$input" "$native/bc.in" > /dev/null
    native_pipeline="bb() { $native/ld-musl-aarch64.so.1 $native/busybox \"\$@\"; }; bc() { bb bc; }; md5sum() { bb md5sum; }; $pipeline"
    "${adb[@]}" shell -T "time $native/ld-musl-aarch64.so.1 $native/busybox sh -c $(shell_quote "$native_pipeline") sh $native/bc.in $native/bc.out" \
        > "$OUT/bc-$variant.native.stdout" 2> "$OUT/bc-$variant.native.time"
    if [[ $variant == full ]]; then
        grep -qx '465d8c01308d0863b6f5669e8a1c69fb  -' "$OUT/bc-full.native.stdout"
    fi
    id=bc-$variant
    EMU_PROFILE=$id
    APP_WAIT_INTERVAL=2 run_guest "$id" "$host" normal /bin/busybox sh -c "bb() { /bin/busybox \"\$@\"; }; $pipeline" sh /bc.in /bc.out
    check_result "$id" "$host" 0
    cmp "$OUT/$id.stdout" "$OUT/$id.native.stdout"
    app_run "$id-close" "$host" --es op close
    check_result "$id-close" "$host" null
    "${adb[@]}" exec-out run-as "$pkg" cat "files/results/$id.wall.tsv" > "$OUT/$id.wall.tsv"
    jq -r '"\(.id) guest nanoseconds: \(.run_ns)"' "$OUT/$id.json"
    grep -E 'mm_|store_io|syscall:|translated_code|translation' "$OUT/$id.wall.tsv"
    unset EMU_PROFILE
done
