# Sourced by check-s24.sh after the :linux store is bootstrapped. The Step 8
# tools in one store, installed from the signed snapshot of docs/step8-results.md,
# at the S24's default pool (MemTotal / 8). S24_STEP8_CASES limits the cases.
step8=${S24_STEP8:-build/step8}
host=${S24_STEP8_HOST:-service}
EMU_VISIBLE=1
APP_TIMEOUT=600
apk=(/sbin/apk --repositories-file /step8-repo/repositories --no-network)
bins=(gh rg uv-musl jq)
for input in "$step8/repo-full.tar" "$step8"/payload/bin/{gh,rg,uv-musl,jq} "$step8/npm-deps.tar"; do
    test -s "$input" || { echo "Missing Step 8 input: $input"; exit 1; }
done
# The fixtures of tests/step8 and the four static release binaries, compressed:
# the link to the phone is the slow part and the binaries shrink to a third.
# S24_STEP8_STAGED=1 continues in a store that already holds the fixtures.
# S24_STEP8_REPO: full (default) stages the package snapshot with them, later
# leaves it out (the static binaries need none), add brings it to a staged store.
native=$DEVICE_NATIVE_DIR/step8
repo=${S24_STEP8_REPO:-full}
stage_repo() {
    stage_guest step8-repo "$host" "$step8/repo-full.tar" /step8-repo.tar 420
    "${adb[@]}" shell -T "run-as $pkg rm -r files/inputs"
    run_guest step8-repo-unpack "$host" normal /bin/busybox sh -ec 'tar -xf /step8-repo.tar && rm /step8-repo.tar && mv /repo /step8-repo'
    check_result step8-repo-unpack "$host" 0
}
if [[ ${S24_STEP8_STAGED:-0} != 1 ]]; then
    payload=$(mktemp "$OUT/payload.XXXXXX")
    COPYFILE_DISABLE=1 tar --no-xattrs -czf "$payload" -C tests/step8 probe.sh data.json jit.cjs lines.txt rust-main.rs js go go-dep rust-dep \
        -C "$PWD/$step8/payload" "${bins[@]/#/bin/}" -C "$PWD/$step8" npm-deps.tar
    stage_guest step8-payload "$host" "$payload" /step8.tar.gz 420
    run_guest step8-unpack "$host" normal /bin/busybox sh -ec 'mkdir /step8 && tar -C /step8 -xzf /step8.tar.gz && rm /step8.tar.gz'
    check_result step8-unpack "$host" 0
    # The static binaries also run natively from the adb shell.
    "${adb[@]}" shell -T "rm -rf $native && mkdir -p $native"
    "${adb[@]}" push "$payload" "$native/payload.tar.gz" > /dev/null
    rm "$payload"
    "${adb[@]}" shell -T "cd $native && tar -xzf payload.tar.gz && rm payload.tar.gz"
    if [[ $repo == full ]]; then stage_repo; fi
elif [[ $repo == add ]]; then
    stage_repo
fi
run_guest step8-tidy "$host" normal /bin/busybox find /step8 -name '._*' -delete
check_result step8-tidy "$host" 0
"${adb[@]}" shell -T "cd $native/bin && chmod 755 ${bins[*]} && ls -l ${bins[*]} ../data.json ../lines.txt" > "$OUT/native-files.txt"
native_run() {
    local label=$1 i=$2 command
    case $label in
        gh) command='bin/gh --version' ;;
        rg) command="bin/rg -n '^alpha' lines.txt" ;;
        uv-musl) command='bin/uv-musl --version' ;;
        jq) command="bin/jq -c '.x | add' data.json" ;;
        *) return 0 ;;
    esac
    "${adb[@]}" shell -T "cd $native && time $command" > "$OUT/$label.$i.native.stdout" 2> "$OUT/$label.$i.native.time"
}

close_instance() {
    app_run "$1" "$host" --es op close
    check_result "$1" "$host" null
}
# Each timed command opens the instance, runs and closes it, as the Mac runner does.
timed() {
    local id=$1 want=$2; shift 2
    close_instance "$id-before"
    run_guest "$id" "$host" network "$@"
    close_instance "$id-close"
    jq -r --arg id "$id" '[$id, .rc, .status, (.open_ns // 0), .spawn_ns, .wait_ns, .run_ns] | @tsv' "$OUT/$id.json" | tee -a "$OUT/step8.tsv"
    # A failing tool is a result to report; the remaining cases still run.
    check_result "$id" "$host" "$want" || failed=1
}
collect_profile() {
    local name=$1 kind
    for kind in wall mem; do
        "${adb[@]}" exec-out run-as "$pkg" cat "files/results/$name.$kind.tsv" > "$OUT/$name.$kind.tsv"
        "${adb[@]}" shell -T "run-as $pkg rm files/results/$name.$kind.tsv"
    done
    python3 scripts/step7-memory.py --host-page-bytes "$DEVICE_PAGE_BYTES" "$OUT/$name.mem.tsv" > "$OUT/$name.memory.json"
    # The event stream of a build is large; the summary is the evidence.
    gzip -9 "$OUT/$name.mem.tsv"
}
reset() {
    local paths=()
    case $1 in
        npm-install) paths=(/step8/js/node_modules /step8/js/package-lock.json /root/.npm) ;;
        npm-test) paths=(/step8/js/node_modules /step8/js/package-lock.json) ;;
        go-build) paths=(/root/.cache/go-build /step8/go/probe) ;;
        go-test) paths=(/root/.cache/go-build) ;;
        cargo-build|cargo-test) paths=(/step8/rust/tiny/target) ;;
    esac
    if (( ${#paths[@]} )); then
        run_guest "reset-$2" "$host" normal /bin/busybox rm -rf "${paths[@]}"
        check_result "reset-$2" "$host" 0
    fi
    if [[ $1 == npm-test ]]; then
        run_guest "deps-$2" "$host" normal /bin/busybox tar -C /step8/js -xf /step8/npm-deps.tar
        check_result "deps-$2" "$host" 0
    fi
}

printf 'id\trc\tstatus\topen_ns\tspawn_ns\twait_ns\trun_ns\n' > "$OUT/step8.tsv"
failed=0
cases=${S24_STEP8_CASES:-node-install node v8 npm-install npm-test go-install go-version go-build go-test \
    rust-install rust-version cargo-new cargo-build cargo-test gh rg uv-musl jq}
for label in $cases; do
    case $label in
        node-install) args=("${apk[@]}" add nodejs npm) ;;
        go-install) args=("${apk[@]}" add go) ;;
        rust-install) args=("${apk[@]}" add rust cargo) ;;
        *) args=(/bin/sh /step8/probe.sh "$label") ;;
    esac
    # Installs and cargo-new change the store once; long builds get one quiet run.
    case $label in
        node-install|go-install|rust-install|cargo-new) reps=0 ;;
        go-build|go-test) reps=${S24_STEP8_LONG_REPS:-1} ;;
        *) reps=${S24_STEP8_REPS:-3} ;;
    esac
    s24_guard > /dev/null
    reset "$label" "$label-p"
    EMU_PROFILE=$label
    # A build's memory event stream is too large to keep: totals only there.
    case $label in go-build|go-test|cargo-build|cargo-test) EMU_PROFILE_SUMMARY=1 ;; esac
    timed "$label-profile" 0 "${args[@]}"
    unset EMU_PROFILE EMU_PROFILE_SUMMARY
    collect_profile "$label"
    for ((i = 1; i <= reps; i++)); do
        reset "$label" "$label-r$i"
        native_run "$label" "$i"
        timed "$label-$i" 0 "${args[@]}"
    done
    tail -c 300 "$OUT/$label-profile.stdout"
done
return "$failed"
