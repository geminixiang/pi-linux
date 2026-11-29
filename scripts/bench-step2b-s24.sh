#!/usr/bin/env bash
# Compare exact historical before/after-poll builds, then the integrated 2b CLI.
set -euo pipefail
cd "$(dirname "$0")/.."
serial=${1:?pass the S24 adb serial}
source scripts/s24-host.sh
is_s24 "$serial" || { echo 'not the S24 serial' >&2; exit 2; }
out=${2:-build/step2b-s24/bench}
runs=${RUNS:-5}
[[ $runs =~ ^[0-9]+$ && $runs -ge 5 ]] || { echo 'RUNS must be at least 5' >&2; exit 2; }
mkdir -p "$out"
out=$(cd "$out" && pwd)
comparison=${COMPARE_MAP:-}
if [[ -n $comparison ]]; then
    variants=(oldmap)
else
    variants=(before after)
fi
for sample in "${variants[@]}"; do
    case "$sample" in
        before) rev=857a053^ ;;
        after) rev=857a053 ;;
        oldmap) rev=$comparison ;;
    esac
    tree="$out/src-$sample"
    mkdir -p "$tree"
    git archive "$rev" | tar -xf - -C "$tree"
    make -C "$tree" build/pilinux-android >&2
    cp "$tree/build/pilinux-android" "$out/$sample"
done
make bench build/probe build/pilinux-android >&2
cp build/pilinux-android "$out/integrated"
adb=(adb -s "$serial")
base=/data/local/tmp/pi-linux
remote=$("${adb[@]}" shell -T "mkdir -p $base && mktemp -d $base/bench2b.XXXXXX")
[[ $remote =~ ^/data/local/tmp/pi-linux/bench2b\.[[:alnum:]]{6}$ ]] || exit 2
trap '"${adb[@]}" shell -T "rm -rf -- $remote" >/dev/null || true' EXIT
benches=(arith sieve copy chase hash qsort)
if [[ -n $comparison ]]; then
    modes=(native oldmap integrated)
    left=oldmap right=integrated
else
    modes=(native probe4 before after integrated)
    left=before right=after
fi
files=(build/probe "$out/integrated")
for v in "${variants[@]}"; do files+=("$out/$v"); done
for b in "${benches[@]}"; do files+=("build/$b"); done
"${adb[@]}" push "${files[@]}" "$remote/" >&2
"${adb[@]}" shell -T "chmod 700 $remote/*"

{
    printf '# S24 step 2b, %s, %s runs; before=%s after=%s integrated=%s\n' \
        "$(date +%F)" "$runs" "$(git rev-parse --short 857a053^)" 857a053 "$(git rev-parse --short HEAD)"
    if [[ -n $comparison ]]; then printf '# Original map revision: %s\n' "$(git rev-parse --short "$comparison")"; fi
    printf '# Android release flags: -O2 for probe/xlat, Cargo --release for pilinux\n'
} | tee "$out/samples.txt"
for b in "${benches[@]}"; do
    "${adb[@]}" shell -T "cd $remote && ./$b" > "$out/$b.expected" 2> "$out/$b.expected.stderr"
    [[ $(cat "$out/$b.expected") =~ ^[0-9a-f]{16}$ && ! -s "$out/$b.expected.stderr" ]]
    for ((i=0; i<runs; i++)); do
        for ((j=0; j<${#modes[@]}; j++)); do
            mode=${modes[$(((i+j)%${#modes[@]}))]}
            case "$mode" in
                native) cmd="./$b" ;;
                probe4) cmd="./probe --stage=4 ./$b" ;;
                *) cmd="./$mode run --root . /$b" ;;
            esac
            sample="$out/$b.$mode.$((i+1))"
            "${adb[@]}" shell -T "cd $remote && export LC_ALL=C && time -p $cmd" > "$sample.stdout" 2> "$sample.stderr"
            cmp "$out/$b.expected" "$sample.stdout"
            elapsed=$(awk '/^real[[:space:]]+[0-9]+\.[0-9]+[[:space:]]*$/{print $2; ++n; next}
                /^(user|sys)[[:space:]]+[0-9]+\.[0-9]+[[:space:]]*$/{next}
                {print "unexpected benchmark stderr: " $0 > "/dev/stderr"; bad=1}
                END{if (bad || n!=1) exit 1}' "$sample.stderr")
            printf 'sample %s %s %d %s %s\n' "$b" "$mode" "$((i+1))" "$elapsed" \
                "$(cat "$sample.stdout")" | tee -a "$out/samples.txt"
        done
    done
    for mode in "${variants[@]}" integrated; do
        "${adb[@]}" shell -T "cd $remote && ./$mode run --stats --regprof --root . /$b" \
            > "$out/$b.$mode.stats.stdout" 2> "$out/$b.$mode.stats.stderr"
        cmp "$out/$b.expected" "$out/$b.$mode.stats.stdout"
    done
done
awk -v benches="${benches[*]}" -v modes="${modes[*]}" -v left="$left" -v right="$right" '
    $1 == "sample" { key=$2 SUBSEP $3; if (!(key in min) || $5 < min[key]) min[key]=$5 }
    END {
        n=split(benches,b," "); m=split(modes,mode," ")
        printf "| Bench | Native min (s) |"
        for(j=2;j<=m;j++) printf " %s |", mode[j]
        printf " %s/%s delta |\n| --- | ---: |", right, left
        for(j=2;j<=m;j++) printf " ---: |"
        print " ---: |"
        for (i=1;i<=n;i++) {
            native=min[b[i],mode[1]]; if (native<=0) exit 1
            printf "| %s | %.3f |",b[i],native
            for(j=2;j<=m;j++) {
                t=min[b[i],mode[j]]; if(t<=0) exit 1
                ratio=t/native; sum[j]+=log(ratio)
                printf " %.3f s / %.3fx |",t,ratio
            }
            delta=min[b[i],right]/min[b[i],left]
            delta_sum+=log(delta)
            printf " %+.1f%% |\n",100*(delta-1)
        }
        printf "| Geomean | — |"
        for(j=2;j<=m;j++) printf " %.3fx |",exp(sum[j]/n)
        printf " %+.1f%% |\n",100*(exp(delta_sum/n)-1)
    }' "$out/samples.txt" | tee "$out/summary.md"
