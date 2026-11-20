#!/usr/bin/env python3
"""Summarize one Step 8 `profile` and `counts` pair (raw files remain TSV)."""
import argparse
import gzip
import json
import sys
from collections import Counter, defaultdict
from pathlib import Path


def counted(path):
    totals = Counter()
    files = defaultdict(Counter)
    keys = {}
    offsets = {}
    pids = {}
    names = {}
    lines = gzip.open(path, 'rt') if path.suffix == '.gz' else path.open()
    for line in lines:
        if line.startswith('#'):
            continue
        fields = line.rstrip('\n').split('\t')
        kind, pid = fields[:2]
        if kind == 'counts':
            names_counts = ('lookups', 'misses', 'recheck_hits', 'direct_exits',
                            'indirect_probes', 'indirect_misses', 'indirect_full_exits')
            values = list(map(int, fields[2:]))
            if len(values) == 6:  # Before the assembly probe, every tag miss exited.
                values.append(values[-1])
            totals.update(dict(zip(names_counts, values, strict=True)))
            continue
        if kind != 'block':
            raise ValueError(f'unexpected trace row: {kind}')
        file, offset, fingerprint, ns = fields[2:]
        ns = int(ns)
        totals['blocks'] += 1
        totals['translate_ns'] += ns
        if file == '-':
            continue
        file = names.setdefault(file, file)
        bit = pids.setdefault(pid, 1 << len(pids))
        location = file, offset
        offsets[location] = offsets.get(location, 0) | bit
        key = file, offset, fingerprint
        row = keys.get(key)
        if row is None:
            # Processes seen, first process, all events, later-process time.
            keys[key] = [bit, bit, 1, 0]
        else:
            if row[0] & bit:
                totals['same_process_repeats'] += 1
                totals['same_process_repeat_ns'] += ns
            else:
                row[0] |= bit
                totals['extra_process_firsts'] += 1
            row[2] += 1
            if bit != row[1]:
                row[3] += ns
        files[file]['blocks'] += 1
    for (file, _), mask in offsets.items():
        files[file]['offsets'] += 1
        files[file]['multi_process_offsets'] += mask.bit_count() > 1
    for (file, _, _), (mask, _, events, later_ns) in keys.items():
        files[file]['multi_process_byte_keys'] += mask.bit_count() > 1
        files[file]['events_on_multi_process_byte_keys'] += events if mask.bit_count() > 1 else 0
        files[file]['later_process_ns'] += later_ns
    for metric in ('blocks', 'offsets', 'multi_process_offsets', 'multi_process_byte_keys',
                   'events_on_multi_process_byte_keys', 'later_process_ns'):
        totals['file_blocks' if metric == 'blocks' else metric] = sum(f[metric] for f in files.values())
    if not 0 <= totals['recheck_hits'] <= totals['misses'] <= totals['lookups']:
        raise ValueError('inconsistent dispatcher counts')
    if not 0 <= totals['indirect_full_exits'] <= totals['indirect_misses'] <= totals['indirect_probes']:
        raise ValueError('inconsistent indirect counts')
    if not 0 < totals['blocks'] <= totals['misses'] - totals['recheck_hits']:
        raise ValueError('no complete translation counts')
    return totals, dict(sorted(files.items(), key=lambda pair: -pair[1]['blocks']))


def sampled(path):
    raw = {k: float(v) for k, v in (line.rstrip('\n').split('\t')
                                   for line in path.open() if not line.startswith('category\t'))}
    calls = Counter()
    stops = defaultdict(dict)
    lock_callers = defaultdict(dict)
    categories = Counter()
    for k, v in raw.items():
        group, _, label = k.partition(':')
        if group in ('syscall', 'syscall_store'):
            calls[label] += v
            categories['syscall_service'] += v
            if group == 'syscall_store':
                categories['store_io_outside_service'] -= v
        elif group.startswith('stop_'):
            stops[label][group.removeprefix('stop_')] = v
        elif group.startswith('lock_caller_'):
            lock_callers[label][group.removeprefix('lock_caller_')] = v
        elif ':' not in k and not k.startswith(('mm_', 'code_bit_', 'kernel_contended_', 'wall')):
            categories['store_io_outside_service' if k == 'store_io' else k] += v
    if abs(sum(categories.values()) - raw['wall']) > 0.001:
        raise ValueError('sampled wall buckets do not add up')
    if lock_callers and abs(sum(v['wall'] for v in lock_callers.values()) - categories['kernel_lock']) > 0.001:
        raise ValueError('kernel-lock caller samples do not add up')
    return {'wall': raw['wall'], 'sections': categories, 'syscalls': dict(calls.most_common()),
            'lock_callers': dict(sorted(lock_callers.items(), key=lambda pair: -pair[1]['wall'])),
            'fault_counts': {k.split(':')[1]: int(v) for k, v in raw.items() if k.startswith('fault_count:')},
            'stops': dict(sorted(stops.items(), key=lambda pair: -pair[1]['drain'])),
            'aggregates': {k: v for k, v in raw.items() if k.startswith(('mm_', 'code_bit_', 'kernel_contended_'))}}


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('wall', type=Path)
    p.add_argument('counts', type=Path)
    args = p.parse_args()
    wall = sampled(args.wall)
    counts, files = counted(args.counts)
    denominator = counts['translate_ns']
    counts['cross_process_translation_ceiling_s'] = (
        wall['sections']['translation'] * counts['later_process_ns'] / denominator if denominator else None)
    json.dump({'sampled': wall, 'counted': counts, 'files': files}, sys.stdout, indent=2)
    print()


if __name__ == '__main__':
    main()
