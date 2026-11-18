#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
export LC_ALL=C

runs=${RUNS:-5}
[[ $runs =~ ^[0-9]+$ && $runs -ge 5 ]] || { echo 'RUNS must be at least 5' >&2; exit 2; }
stages=(1 2 3 4)
case ${1:-} in
    '') ;;
    --stage4-only) stages=(4);;
    *) echo 'Usage: scripts/run-s24.sh [--stage4-only]' >&2; exit 2;;
esac
benches=(arith sieve copy chase hash qsort)
modes=(0 "${stages[@]}")
remote=/data/local/tmp/pi-linux
phone() { adb devices | awk '$1 ~ /^100[.]118[.]232[.]66:/ && $2 == "device" && !seen++ {print $1}'; }
serial=$(phone)
[[ -n $serial ]] || { echo 'Galaxy S24 is not reachable via adb' >&2; exit 75; }

on_error() {
    if [[ $(phone) != "$serial" ]]; then
        echo 'Galaxy S24 disconnected' >&2
        exit 75
    fi
    exit 1
}
make all >&2
adb -s "$serial" shell "mkdir -p $remote" >&2 || on_error
artifacts=(build/probe)
for b in "${benches[@]}"; do artifacts+=("build/$b"); done
adb -s "$serial" push "${artifacts[@]}" "$remote/" >&2 || on_error

scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
printf '# S24 probe 1: %s, runs=%s, stages=%s, commit=%s\n' \
    "$(date +%F)" "$runs" "${stages[*]}" "$(git rev-parse --short HEAD)"

# Separate host-side capture of stderr lets us time the remote process, not
# adb. Reject noise/malformed output instead of accepting an empty sample.
run() {
    if ! adb -s "$serial" shell -T "cd $remote && $1" >"$scratch/out" 2>"$scratch/err"; then
        printf 'Failed: %s\n' "$1" >&2
        while IFS= read -r line; do printf '%s\n' "$line" >&2; done <"$scratch/err"
        on_error
    fi
    checksum=$(<"$scratch/out")
    if [[ ! $checksum =~ ^[0-9a-f]{16}$ ]] || ! printf '%s\n' "$checksum" | cmp -s - "$scratch/out"; then
        printf 'Expected one checksum line: %s\n' "$1" >&2
        exit 1
    fi
    if [[ -n ${expected:-} && $checksum != "$expected" ]]; then
        printf 'Checksum mismatch: %s, expected %s got %s\n' "$1" "$expected" "$checksum" >&2
        exit 1
    fi
}

for b in "${benches[@]}"; do
    expected=''
    run "./$b"
    expected=$checksum
    for stage in "${stages[@]}"; do run "./probe --stage=$stage ./$b"; done
    printf '# preflight %s stages %s: %s\n' "$b" "${stages[*]}" "$expected"
done

for b in "${benches[@]}"; do
    expected=''
    run "./$b"
    expected=$checksum
    for ((i = 0; i < runs; i++)); do
        # Rotate native + selected stages to limit systematic ordering effects.
        for ((j = 0; j < ${#modes[@]}; j++)); do
            stage=${modes[$(((i + j) % ${#modes[@]}))]}
            if ((stage == 0)); then cmd="./$b"; else cmd="./probe --stage=$stage ./$b"; fi
            run "time -p $cmd"
            real=$(awk '$1=="real" && $2 ~ /^[0-9]+\.[0-9]+$/ {print $2; n++} END {if (n!=1) exit 1}' "$scratch/err")
            printf 'sample %s %s %s %s %s\n' "$b" "$stage" "$((i+1))" "$real" "$checksum" | tee -a "$scratch/samples"
        done
    done
    for stage in "${stages[@]}"; do
        run "./probe --stage=$stage --stats ./$b"
        stats=$(awk '/^blocks=.*tlb_hit_rate=.*dispatcher_exits=/ {print; n++} END {if (n!=1) exit 1}' "$scratch/err")
        printf 'stats %s %s %s\n' "$b" "$stage" "$stats"
    done
done

awk -v benches="${benches[*]}" -v stages="${stages[*]}" '
    { key = $2 SUBSEP $3; if (!(key in min) || $5 < min[key]) min[key] = $5 }
    END {
        n = split(benches, b, " ")
        count = split(stages, stage, " ")
        printf "| Bench | Native min (s) |"
        for (j = 1; j <= count; j++) printf " Stage %d (s / ratio) |", stage[j]
        printf "\n| --- | ---: |"
        for (j = 1; j <= count; j++) printf " ---: |"
        print ""
        for (i = 1; i <= n; i++) {
            native = min[b[i], 0]; if (native <= 0) exit 1
            printf "| %s | %.2f |", b[i], native
            for (j = 1; j <= count; j++) {
                t = min[b[i],stage[j]]; if (t <= 0) exit 1
                ratio = t / native; sum[j] += log(ratio)
                printf " %.2f / %.2fx |", t, ratio
            }
            print ""
        }
        printf "| Geometric mean | — |"
        for (j = 1; j <= count; j++) printf " %.3fx |", exp(sum[j] / n)
        print ""
    }' "$scratch/samples"
