#!/usr/bin/env python3
"""Summarize S24 wall profiles for docs/kernel-wakeups.md and docs/kernel-lock.md.

Usage: s24-lock-summary.py split WALL.tsv...    one row per profile: the wall split
                                                and the syscall attempt counters
       s24-lock-summary.py holds WALL.tsv       who holds the kernel lock, how long
"""
import sys
from collections import defaultdict

SPLIT = ('wall', 'translated_code', 'kernel_lock', 'kernel_other', 'translation',
         'translator_lock', 'store_io', 'dispatcher', 'lease_drain', 'no_active_worker')


def read(path):
    rows = {}
    with open(path) as f:
        next(f)
        for line in f:
            key, value = line.rstrip('\n').split('\t')
            rows[key] = float(value)
    return rows


def total(rows, prefix):
    return sum(v for k, v in rows.items() if k.startswith(prefix))


def split(paths):
    print('\t'.join(('profile',) + SPLIT + ('lock_share', 'syscall_done', 'syscall_parked',
                                            'syscall_futile_wake', 'contended_sum')))
    for path in paths:
        rows = read(path)
        values = [rows.get(k, 0.0) for k in SPLIT]
        share = rows.get('kernel_lock', 0.0) / rows['wall']
        counts = [int(total(rows, p + ':')) for p in ('syscall_done', 'syscall_parked', 'syscall_futile_wake')]
        print('\t'.join([path] + [f'{v:.1f}' for v in values] + [f'{share:.3f}'] + [str(c) for c in counts]
                        + [f"{rows.get('kernel_contended_wait_sum', 0.0):.1f}"]))


def holds(path):
    rows = read(path)
    wall = rows['wall']
    labels = defaultdict(dict)
    hist = defaultdict(lambda: defaultdict(int))
    for key, value in rows.items():
        kind, _, label = key.partition(':')
        if kind == 'lock_hold_hist':
            label, _, upper = label.rpartition(':')
            hist[label][int(upper)] += int(value)
        elif kind in ('lock_hold_count', 'lock_hold_sum', 'lock_hold_max', 'lock_blocked_by', 'lock_caller_wait',
                      'lock_caller_wall'):
            labels[label][kind] = value
    held = sum(v.get('lock_hold_sum', 0.0) for v in labels.values())
    blocked = sum(v.get('lock_blocked_by', 0.0) for v in labels.values())
    print(f'# wall {wall:.1f} s, lock held {held:.1f} s ({held / wall:.0%} of wall), '
          f"contended waits {blocked:.1f} task-s, sampled lock wait {rows.get('kernel_lock', 0.0):.1f} s")
    print('label\tholds\theld_s\tshare_of_held\tmean_us\tp50_us\tp99_us\tmax_ms\tblocked_by_s\twaited_s\twait_wall_s')
    order = sorted(labels, key=lambda l: -labels[l].get('lock_hold_sum', 0.0))
    for label in order[:int(sys.argv[3]) if len(sys.argv) > 3 else 20]:
        v = labels[label]
        n = int(v.get('lock_hold_count', 0))
        s = v.get('lock_hold_sum', 0.0)
        print(f"{label}\t{n}\t{s:.2f}\t{s / held:.1%}\t{s / max(n, 1) * 1e6:.1f}\t{quantile(hist[label], .5)}"
              f"\t{quantile(hist[label], .99)}\t{v.get('lock_hold_max', 0.0) * 1e3:.1f}"
              f"\t{v.get('lock_blocked_by', 0.0):.2f}\t{v.get('lock_caller_wait', 0.0):.2f}"
              f"\t{v.get('lock_caller_wall', 0.0):.2f}")
    # Who the sampled lock wait is: the callers that wait, largest first.
    sampled = sum(v.get('lock_caller_wall', 0.0) for v in labels.values())
    waiters = sorted(labels, key=lambda l: -labels[l].get('lock_caller_wall', 0.0))[:8]
    print(f'# sampled lock wait {sampled:.1f} s by caller: '
          + ', '.join(f"{l} {labels[l].get('lock_caller_wall', 0.0):.1f}" for l in waiters))
    # Step 1 of docs/kernel-lock.md §4: whose holds the faults waited behind, and
    # the timed steps inside the execve and task-exit holds.
    behind = {k.split(':', 1)[1]: v for k, v in rows.items() if k.startswith('fault_wait_sum:')}
    if behind:
        whole = sum(behind.values())
        print('# fault waits behind: ' + ', '.join(f'{k} {v:.2f} s ({v / whole:.0%})' for k, v in sorted(behind.items())))
    steps = [(k.split(':', 1)[1], v, rows.get('lock_step_count:' + k.split(':', 1)[1], 0))
             for k, v in rows.items() if k.startswith('lock_step_sum:')]
    if steps:
        print('# steps inside holds: ' + ', '.join(f'{k} {v:.2f} s / {int(n)}' for k, v, n in steps))
    every = defaultdict(int)
    for h in hist.values():
        for upper, n in h.items():
            every[upper] += n
    print(f'# all holds: p50 < {quantile(every, .5)} us, p90 < {quantile(every, .9)} us, '
          f'p99 < {quantile(every, .99)} us, p99.9 < {quantile(every, .999)} us')
    # Held time by bucket: how much of the held time is in long holds.
    weight = {u: n * u * 0.75 for u, n in every.items()}  # a bucket's midpoint is 3/4 of its upper bound
    whole = sum(weight.values())
    for limit in (10_000, 100_000, 1_000_000):
        part = sum(w for u, w in weight.items() if u > limit)
        print(f'# held time in holds over {limit // 1000} us (estimated from buckets): {part / whole:.0%}')


def quantile(h, q):
    """Upper bound, in microseconds, of the bucket that holds quantile q."""
    n = sum(h.values())
    if n == 0:
        return '-'
    seen = 0
    for upper in sorted(h):
        seen += h[upper]
        if seen >= q * n:
            return f'{upper / 1000:g}'
    return '-'


if __name__ == '__main__':
    if sys.argv[1] == 'split':
        split(sys.argv[2:])
    elif sys.argv[1] == 'holds':
        holds(sys.argv[2])
    else:
        sys.exit(__doc__)
