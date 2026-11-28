# Sourced after both bootstraps. Compare the same staged signed package corpus.
step7_reference=${EMU_STEP7_REFERENCE:-build/step7/mac-matched-groups/run.2Cue5M}
curl_reference=${EMU_CURL_INDEX:-$step7_reference/native.curl.out}
host=service
APP_TIMEOUT=360
EMU_VISIBLE=1
failed=0
apk=(/sbin/apk --repositories-file /step7/repositories --no-network)
close_instance() {
    local id=$1
    app_run "$id" "$host" --es op close
    check_result "$id" "$host" null
}
profile_collect() {
    local name=$1 kind
    close_instance "$name-close"
    for kind in wall mem; do
        "${adb[@]}" exec-out run-as "$pkg" cat "files/results/$name.$kind.tsv" > "$OUT/$name.$kind.tsv"
    done
    python3 scripts/step7-memory.py --host-page-bytes "${DEVICE_PAGE_BYTES:-16384}" "$OUT/$name.mem.tsv" > "$OUT/$name.memory.json"
    unset EMU_PROFILE
}
stage_guest step7-stage "$host" "$step7_reference/stage.tar" /step7-stage.tar 420
run_guest step7-unpack "$host" normal /bin/busybox sh -ec 'tar -xf /step7-stage.tar && rm /step7-stage.tar'
check_result step7-unpack "$host" 0
EMU_PROFILE=install
run_guest install "$host" normal "${apk[@]}" add python3 git curl
check_result install "$host" 0
profile_collect install
cmp "$step7_reference/native.install.0.out" "$OUT/install.stdout"
run_guest remove-fixtures "$host" normal /bin/busybox rm -r /step7
check_result remove-fixtures "$host" 0
run_guest step7-tree "$host" raw /bin/busybox tar -cf - .
check_result step7-tree "$host" 0
python3 scripts/step2a-tree-manifest.py --normalize-apk-log-time "$OUT/step7-tree.stdout" > "$OUT/step7.tree"
diff -u "$step7_reference/native.tree" "$OUT/step7.tree" > "$OUT/step7.tree.diff" || { head -40 "$OUT/step7.tree.diff"; exit 1; }
shasum -a 256 "$OUT/step7.tree"

for i in 1 2 3 4 5 profiled; do
    close_instance "before-startup-$i"
    if [[ $i == profiled ]]; then EMU_PROFILE=startup; fi
    for run in cold second; do
        id=startup-$i-$run
        run_guest "$id" "$host" normal /usr/bin/python3 -c pass
        check_result "$id" "$host" 0
        jq -c '{id, pid, open_ns, run_ns}' "$OUT/$id.json"
    done
    if [[ $i == profiled ]]; then profile_collect startup; fi
done

stage_guest step7-workloads "$host" tests/step7-workloads.sh /step7-workloads.sh 420
for work in python git gc clone curl; do
    EMU_PROFILE=$work
    case $work in clone|curl) network=network ;; *) network=normal ;; esac
    run_guest "$work" "$host" "$network" /bin/sh /step7-workloads.sh "$work"
    check_result "$work" "$host" 0 || failed=1
    profile_collect "$work"
    expected=$step7_reference/native.$work.out
    if [[ $work == curl ]]; then expected=$curl_reference; fi
    cmp "$expected" "$OUT/$work.stdout" || failed=1
done

# The seven-module suite is the long part; a driver may run it in a later call.
if [[ ${DEVICE_SKIP_PYTHON_SUITE:-0} == 1 ]]; then return "$failed"; fi
fixture=python3-tests-3.14.10-r2.apk
stage_guest python-test-apk "$host" "$step7_reference/$fixture" "/$fixture" 420
run_guest python-test-install "$host" normal /sbin/apk --repositories-file /dev/null --no-network add "/$fixture"
check_result python-test-install "$host" 0
stage_guest python-ignores "$host" tests/step7-python-ignore.txt /step7-python-ignore.txt 420
EMU_PROFILE=tests
run_guest tests "$host" normal /bin/sh /step7-workloads.sh tests \
    -v --ignorefile /step7-python-ignore.txt --randseed 20261120 --timeout 300 \
    test_grammar test_long test_float test_struct test_threading test_subprocess test_os
check_result tests "$host" 0 || failed=1
profile_collect tests
python3 - "$step7_reference/native.tests.out" "$OUT/tests.stdout" <<'PY' || failed=1
import runpy
import sys
from pathlib import Path

outcomes = runpy.run_path('scripts/step7-compare.py')['outcomes']
ref, guest = [outcomes(Path(path)) for path in sys.argv[1:]]
print('Reference:', ref[:2], 'Guest:', guest[:2])
for label, delta in [('native only', ref[2] - guest[2]), ('guest only', guest[2] - ref[2])]:
    for (test, result), count in sorted(delta.items()):
        print(f'{label}: {count} x {test} ... {result}')
sys.exit(not (ref == guest and ref[0] == ['SUCCESS'] and ref[2]))
PY
return "$failed"
