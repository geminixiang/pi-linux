#!/usr/bin/env python3
"""Where translated code spends its time: summarize a PL_WALL_PROFILE file taken
with PL_WALL_PCS=1 and/or a PL_XLAT_PROFILE file taken with PL_XLAT_MIX=1
(docs/translation-cost.md). Raw files stay TSV; this only adds them up."""
import argparse
import collections
import gzip
from pathlib import Path

# Host functions the sampler finds while a worker is in translated code.
GROUPS = {
    'helper': ('xl_mmu', 'xl_mmu_access', 'resolve', 'access', 'pte', 'xl_cas'),
    'exit': ('xl_enter', 'xl_leave', 'xl_guard_resume'),
    'indirect_probe': ('xl_indirect',),
}
MEMORY = ('mem_addr', 'mem_split', 'mem_tlb', 'mem_access', 'mem_wb')


def rows(path):
    opener = gzip.open if str(path).endswith('.gz') else open
    with opener(path, 'rt') as f:
        for line in f:
            if line and not line.startswith('#'):
                yield line.rstrip('\n').split('\t')


def counts(path):
    c = collections.Counter()
    tags, static, guest, spill = {}, {}, {}, {}
    for r in rows(path):
        if r[0] == 'counts':
            for k, v in zip(('lookups', 'misses', 'recheck', 'direct_exits', 'ic_probes', 'ic_misses', 'ic_full'), r[2:]):
                c[k] += int(v)
        elif r[0] == 'mmu':
            for k, v in zip(('refills', 'splits', 'split_commits', 'atomics', 'stxr', 'faults'), r[2:]):
                c[k] += int(v)
        elif r[0] == 'mix':
            c['blocks'], c['published'] = int(r[2]), int(r[4])
        elif r[0] == 'mix_tag':
            tags[r[1]], static[r[1]] = int(r[2]), int(r[3])
        elif r[0] == 'mix_guest':
            guest[r[1]] = int(r[2])
        elif r[0] == 'mix_spill':
            spill[r[1]] = int(r[2])
        elif r[0] == 'mix_share':
            c['share_any'], c['share_sp'] = int(r[2]), int(r[4])
    insns = sum(guest.values())
    hot = sum(tags.values())
    mem = sum(guest.get(k, 0) for k in ('load', 'store', 'pair', 'sp_mem', 'vec_mem'))
    print(f'guest instructions {insns / 1e9:.2f} G in {c["blocks"] / 1e9:.2f} G blocks '
          f'({insns / max(c["blocks"], 1):.2f} per block); host words on the hit path {hot / 1e9:.2f} G: '
          f'{hot / max(insns, 1):.2f} per guest instruction')
    print('guest class: ' + ', '.join(f'{k} {v / insns:.1%}' for k, v in guest.items() if v))
    print(f'memory instructions {mem / 1e9:.2f} G ({mem / insns:.1%}), SP-based {guest.get("sp_mem", 0) / max(mem, 1):.1%} of them')
    for k, v in sorted(tags.items(), key=lambda kv: -kv[1]):
        if v:
            print(f'  host {k:11} {v / 1e9:8.2f} G {v / hot:6.1%}  per guest insn {v / insns:5.2f}  static {static[k] / 1e6:.1f} M')
    mwords = sum(tags.get(k, 0) for k in MEMORY)
    print(f'memory host words {mwords / hot:.1%} of the hit path, {mwords / max(mem, 1):.1f} per access')
    if 'share_any' in c:
        print(f'accesses after one with the same unchanged base in their block: {c["share_any"] / max(mem, 1):.1%} '
              f'({c["share_sp"] / max(mem, 1):.1%} on SP)')
    print('spills per register (G): ' + ', '.join(f'{k} {v / 1e9:.2f}' for k, v in spill.items()))
    print(f'TLB refills {c["refills"] / 1e6:.1f} M ({c["refills"] / max(mem, 1):.2%} of accesses), atomics through the helper '
          f'{c["atomics"] / 1e6:.1f} M (STXR {c["stxr"] / 1e6:.1f} M), page-crossing {c["splits"] / 1e6:.2f} M, '
          f'faults {c["faults"] / 1e6:.2f} M')
    print(f'indirect: {c["ic_probes"] / 1e6:.0f} M probes, {c["ic_misses"] / 1e6:.0f} M misses '
          f'({c["ic_misses"] / max(c["ic_probes"], 1):.1%}), {c["ic_full"] / 1e6:.1f} M full exits; '
          f'direct fallback exits {c["direct_exits"] / 1e6:.1f} M; table lookups {c["lookups"] / 1e6:.1f} M, misses {c["misses"] / 1e6:.2f} M')


def wall(path, top):
    v, symbols, blocks = {}, collections.Counter(), []
    for r in rows(path):
        if r[0].startswith('pc_symbol:'):
            symbols[r[0][10:]] += float(r[1])
        elif r[0] == 'pc_block':
            blocks.append(r)
        elif len(r) == 2:
            try:
                v[r[0]] = float(r[1])
            except ValueError:
                pass
    code = v.get('translated_code', 0)
    print(f'sampled wall {v["wall"]:.2f} s, translated code {code:.2f} s, translation {v.get("translation", 0):.2f} s, '
          f'translator lock {v.get("translator_lock", 0):.2f} s, dispatcher {v.get("dispatcher", 0):.2f} s, '
          f'kernel lock {v.get("kernel_lock", 0):.2f} s')
    moved = v.get('pc_moved', 0)
    seconds = {k[7:]: s for k, s in v.items() if k.startswith('pc_tag:')}
    grouped = collections.Counter()
    for name, s in symbols.items():
        group = next((g for g, names in GROUPS.items() if name in names), 'other host code')
        grouped[group] += s
    attributed = sum(seconds.values()) + sum(grouped.values())
    print(f'  PC samples: {attributed:.2f} s attributed, {moved:.2f} s left translated code before the PC was read')
    for k, s in sorted(list(seconds.items()) + [(f'[{g}]', s) for g, s in grouped.items()], key=lambda kv: -kv[1]):
        print(f'  {k:18} {s:7.3f} s {s / attributed:6.1%}')
    mem = sum(seconds.get(k, 0) for k in MEMORY)
    print(f'  memory tags {mem:.2f} s ({mem / attributed:.1%}); checks only (addr, split, tlb) '
          f'{sum(seconds.get(k, 0) for k in MEMORY[:3]):.2f} s')
    total = sum(float(b[2]) for b in blocks)
    insns = sum(float(b[2]) * int(b[3]) for b in blocks)
    words = sum(float(b[2]) * int(b[4]) for b in blocks)
    print(f'  {len(blocks)} hottest blocks: {total:.2f} s ({total / attributed:.1%}); time-weighted '
          f'{words / max(insns, 1e-9):.2f} hot host words per guest instruction')
    for b in blocks[:top]:
        print(f'    {b[1]} {float(b[2]):.3f} s {b[3]} guest insns {b[4]} hot words ({int(b[4]) / max(int(b[3]), 1):.1f}x)')


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('files', nargs='+', type=Path)
    p.add_argument('--top', type=int, default=10)
    args = p.parse_args()
    for path in args.files:
        print(f'== {path}')
        kinds = {r[0] for r in rows(path)}
        if 'mix' in kinds or 'counts' in kinds:
            counts(path)
        if 'wall' in kinds:
            wall(path, args.top)


if __name__ == '__main__':
    main()
