# Host process kill, not pl_kill of a guest PID. FSCK precedes worker reopen.
step7_reference=${EMU_STEP7_REFERENCE:-build/step7/mac-matched-groups/run.2Cue5M}
fixture=${EMU_KILL_FIXTURE:-build/step4/kill-check/run.w4eoiv/fixture.apk}
host=service
store=files/writable-service
EMU_VISIBLE=1
APP_TIMEOUT=120
stage_guest kill-stage4 "$host" "$fixture" /fixture.apk 420
stage_guest kill-stage7 "$host" "$step7_reference/stage.tar" /step7-stage.tar 420
run_guest kill-unpack "$host" normal /bin/busybox sh -ec 'tar -xf /step7-stage.tar && rm /step7-stage.tar'
check_result kill-unpack "$host" 0

for step in 4 7; do
    if [[ $step == 4 ]]; then
        add='/sbin/apk --repositories-file /dev/null --no-network --allow-untrusted add /fixture.apk'
        remove='/sbin/apk --repositories-file /dev/null --no-network del pi-step4-fixture'
    else
        add='/sbin/apk --repositories-file /step7/repositories --no-network add python3 git curl'
        remove='/sbin/apk --repositories-file /step7/repositories --no-network del python3 git curl'
    fi
    id=kill-step$step
    run_guest "$id-control-add" "$host" normal /bin/busybox sh -ec "$add"
    check_result "$id-control-add" "$host" 0
    run_guest "$id-control-del" "$host" normal /bin/busybox sh -ec "$remove"
    check_result "$id-control-del" "$host" 0
    app_run "$id-close" "$host" --es op close
    check_result "$id-close" "$host" null
    # Close seals a short journal instead of emptying it: count from here.
    sealed=$("${adb[@]}" shell -T "run-as $pkg stat -c %s $store/meta/journal")
    [[ $sealed =~ ^[0-9]+$ ]]
    "${adb[@]}" shell -T "run-as $pkg test -f $store/meta/clean"
    worker=$(jq -r .pid "$OUT/$id-close.json")
    client=$(jq -r .ui_pid "$OUT/$id-close.json")
    [[ $worker =~ ^[0-9]+$ && $client =~ ^[0-9]+$ && $worker != "$client" ]]
    test "$("${adb[@]}" shell -T "pidof $pkg:linux")" = "$worker"
    # Sync externally on an actual mutation during add, not on command dispatch.
    argv=$(jq -cn --args '$ARGS.positional' -- /bin/busybox sh -ec "while :; do echo installing-step$step; $add; echo removing-step$step; $remove; done")
    app_launch ui "$id" "$host" "${options[@]}" --ez spool true --es argv "$argv"
    "${adb[@]}" shell -T "run-as $pkg sh -ec $(shell_quote "
        for i in \$(seq 1 300); do
            bytes=\$(stat -c %s $store/meta/journal)
            marks=files/results/$id.stdout
            if [ \"\$bytes\" -ge $((sealed + 1000)) ] && [ -f \"\$marks\" ] &&
                [ \"\$(grep -E '^(installing|removing)-step' \"\$marks\" | tail -1)\" = installing-step$step ]; then
                kill -9 $worker
                echo worker=$worker journal_before_kill=\$bytes sealed=$sealed
                exit 0
            fi
            sleep .02
        done
        exit 1
    ")" | tee "$OUT/$id.kill.txt"
    app_wait "$id" 30
    fetch_spool "$id"
    jq -e --argjson client "$client" '.ui_pid == $client and .rc == -10000 and .status == null and (.error | contains("disconnected"))' "$OUT/$id.json" > /dev/null
    grep -qx "installing-step$step" <(head -1 "$OUT/$id.stdout")
    "${adb[@]}" shell -T "dumpsys activity exit-info $pkg" > "$OUT/$id.exits.txt"
    grep -A1 -E "pid=$worker[[:space:]]" "$OUT/$id.exits.txt" | grep -E 'reason=2 .*status=9'
    app_run "$id-fsck" in --es op fsck-service
    check_result "$id-fsck" in null
    jq -e '.missing == 0' "$OUT/$id-fsck.json" >/dev/null
    jq -c '. | {id, journal_tail, garbage, torn, missing}' "$OUT/$id-fsck.json"
    run_guest "$id-reopen" "$host" normal /sbin/apk --repositories-file /dev/null --no-network info
    check_result "$id-reopen" "$host" 0
    jq -e --argjson old "$worker" '.pid != $old and .open_ns > 0' "$OUT/$id-reopen.json" > /dev/null
    # Remove any package which made it into the database before the kill.
    run_guest "$id-clean" "$host" normal /bin/busybox sh -c "$remove || true"
    check_result "$id-clean" "$host" 0
done
