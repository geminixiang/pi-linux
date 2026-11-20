#!/usr/bin/env python3
"""Summarize PL_MEMORY_PROFILE events; shared and idle arenas count once in the total."""
import argparse
import json
import os
from pathlib import Path


MAPPING_CALLS = {'munmap', 'mremap', 'mprotect', 'madvise', 'mmap', 'brk'}


def flush_bucket(cause, mode, shared):
    """The causes of a whole-arena flush in docs/code-invalidation.md §6."""
    if mode in ('bound', 'error'):
        return 'retired_' + mode
    if shared == '1':
        return 'shared'
    if cause == 'cache_full':
        return 'arena_full'
    if cause.startswith('syscall:') and cause.split(':')[2] in MAPPING_CALLS:
        return 'unmap_remap_protect'
    return 'code_write'


def summarize(path, page):
    arenas = {}  # id -> (reserved, metadata, emitted, slots, highest offset written)
    bindings = {}  # (space, tid) -> (pid, arena)
    peaks = [0] * 6
    processes = {}
    images = {}
    hits = misses = 0
    snapshot_rejections = []
    live = {}
    flushes = {'total': 0, 'detached': 0, 'by_bucket': {}, 'by_cause': {}}
    retired = {'calls': 0, 'calls_that_retired': 0, 'pages': 0, 'blocks': 0, 'bytes': 0, 'by_cause': {}}
    reuse_faults = []
    pool = None
    with path.open() as stream:
        for line in stream:
            assert pool is None, 'events after pool summary'
            op, *args = line.rstrip('\n').split('\t')
            if op == 'alloc':
                arena, reserve, metadata = args
                assert arena not in arenas
                arenas[arena] = (int(reserve), int(metadata), 0, 0, 0)
            elif op == 'use':
                arena, size, slots, *change = args
                reserve, metadata, _, _, touched = arenas[arena]
                if change:
                    metadata, = map(int, change)
                size, slots = int(size), int(slots)
                arenas[arena] = (reserve, metadata, size, slots, max(size, touched))
            elif op == 'free':
                arena, = args
                assert all(a != arena for _, a in bindings.values())
                del arenas[arena]
            elif op == 'bind':
                space, tid, pid, arena = args
                assert (space, tid) not in bindings and arena in arenas
                bindings[space, tid] = (pid, arena)
            elif op == 'move':
                space, arena = args
                assert arena in arenas
                for key, (pid, _) in bindings.items():
                    if key[0] == space:
                        bindings[key] = (pid, arena)
            elif op == 'unbind':
                del bindings[tuple(args)]
            elif op == 'image':
                pid, image = args
                images.setdefault(pid, []).append(image)
            elif op == 'fork':
                pid, parent = args
                images[pid] = images[parent][-1:]
            elif op == 'snapshot':
                arena, ok, saved_pages = args
                assert arena in arenas and ok in ('0', '1')
                if ok == '0':
                    snapshot_rejections.append(int(saved_pages))
            elif op == 'reuse_faults':
                arena, pages, address, errno = args
                assert arena in arenas
                reuse_faults.append({'pages': int(pages), 'first_address': address, 'errno': int(errno)})
            elif op == 'reuse':
                arena, hit = args
                assert arena in arenas and hit in ('0', '1')
                hits += hit == '1'
                misses += hit == '0'
            elif op == 'code_flush':
                _space, arena, cause, mode, shared = args
                assert mode in ('detach', 'in_place', 'bound', 'error') and shared in ('0', '1')
                flushes['total'] += 1
                flushes['detached'] += mode == 'detach'
                for table, key in (('by_bucket', flush_bucket(cause, mode, shared)), ('by_cause', cause)):
                    flushes[table][key] = flushes[table].get(key, 0) + 1
            elif op == 'code_invalidate':
                _space, arena, cause, pages, blocks, size = args
                assert arena in arenas
                retired['calls'] += 1
                retired['calls_that_retired'] += blocks != '0'
                by_cause = retired['by_cause'].setdefault(cause, [0, 0, 0])
                for i, (key, value) in enumerate(zip(('pages', 'blocks', 'bytes'), map(int, (pages, blocks, size)))):
                    retired[key] += value
                    by_cause[i] += value
            elif op.startswith('live_'):
                live[op], = map(int, args)
            elif op == 'pool':
                pool, = map(int, args)
            else:
                raise ValueError(f'unknown event: {line!r}')

            summed = [sum(a[i] for a in arenas.values()) for i in range(4)]
            touched = sum((a[4] + page - 1) // page * page for a in arenas.values())
            peaks = list(map(max, zip(peaks, [*summed, touched, len(arenas)])))
            by_process = {}
            for pid, arena in bindings.values():
                by_process.setdefault(pid, set()).add(arena)
            for pid, ids in by_process.items():
                current = [sum(arenas[i][field] for i in ids) for field in (2, 3, 1)]
                processes[pid] = list(map(max, zip(processes.get(pid, [0, 0, 0]), current)))

    assert pool is not None and not arenas and not bindings, 'incomplete memory profile'
    return {
        'instance_peaks': dict(zip(('arena_bytes_reserved', 'arena_metadata_bytes', 'arena_bytes_used',
                                    'slots_used', 'code_pages_touched_bytes', 'arenas'), peaks)),
        'guest_pool_peak_bytes': pool,
        'live_file_frames': live,
        'whole_arena_flushes': flushes,
        'invalidations_by_page': retired,
        'image_cache_hits': hits,
        'image_cache_validation_misses': misses,
        'image_cache_validation_faults': reuse_faults,
        'image_cache_rejected_snapshot_page_counts': snapshot_rejections,
        'process_peaks': {
            pid: {'arena_bytes_used': size, 'arena_metadata_bytes': metadata, 'slots_used': slots,
                  'images': images.get(pid, [])}
            for pid, (size, slots, metadata) in processes.items()
        },
    }


if __name__ == '__main__':
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument('trace', type=Path)
    cli.add_argument('--host-page-bytes', type=int, default=os.sysconf('SC_PAGE_SIZE'))
    args = cli.parse_args()
    print(json.dumps(summarize(args.trace, args.host_page_bytes), indent=2))
