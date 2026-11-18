#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
probe=$1
for stage in 1 2 3 4; do
    [[ $("$probe" --stage="$stage" build/edge-ok) == edge-ok ]]
    for fixture in BAD_WRITE BAD_EXEC BAD_SPLIT BAD_INSN; do
        if out=$("$probe" --stage="$stage" "build/edge-$fixture" 2>&1); then
            echo "Unexpected success: stage $stage $fixture" >&2; exit 1
        fi
        case $fixture in
            BAD_WRITE|BAD_EXEC|BAD_SPLIT) pattern='guest permission fault at 0x';;
            BAD_INSN) pattern='unsupported instruction at pc 0x210000: 0xd53b4200';;
        esac
        [[ $out == "probe: $pattern"* ]] || { printf '%s\n' "$out" >&2; exit 1; }
    done
    out=$("$probe" --stage="$stage" --stats build/edge-TLB_COLLISION 2>&1)
    [[ $out == *' tlb_hits=2 tlb_misses=2 '* ]] || { printf 'stage %s: TLB conflict: %s\n' "$stage" "$out" >&2; exit 1; }
    printf 'stage %s: stack, spills, cross-page access, branches, faults and TLB conflict passed\n' "$stage"
done
