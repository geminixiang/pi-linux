#!/usr/bin/env bash
# Profile the staged Step 8 workloads; this is not the quiet timing driver.
set -euo pipefail
cd "$(dirname "$0")/.."
out=$(cd "${1:?usage: step8-followup.sh EVIDENCE_DIR LABEL}" && pwd)
result=$out/followup/${2:?supply a fresh result label}
mkdir -p "$out/followup"
mkdir "$result"
cc -std=c11 -Wall -Wextra -Werror -Iinclude tests/step8/run.c build/libpilinux.dylib \
    -Wl,-rpath,@executable_path/.. -o "$out/followup-run"
run() { "$out/followup-run" "$out/$1" 312 120000 "$2" "${@:3}"; }
run go-full "$result/reset-go.log" /bin/rm -rf /root/.cache/go-build
run node-full "$result/reset-node.log" /bin/sh -ec 'rm -rf /step8/js/node_modules; tar -C /step8/js -xf /step8/npm-deps.tar'
for spec in go-full:go-build node-full:npm-test go-full:go-version go-runtime/store:go-preempt; do
    store=${spec%:*} label=${spec#*:}
    count=1
    case "$label" in go-version|go-preempt) count=5 ;; esac
    for ((i=1;i<=count;i++)); do
        prefix=$result/$label.$i
        rc=0
        PL_WALL_PROFILE="$prefix.wall" run "$store" "$prefix.log" /bin/sh /step8/probe.sh "$label" \
            > "$prefix.out" 2> "$prefix.err" || rc=$?
        echo "$label $i $rc"
        printf '%s\n' "$rc" > "$prefix.status"
    done
done
