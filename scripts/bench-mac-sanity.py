#!/usr/bin/env python3
"""Compare the two translated Mac runners, never against native CPU time."""
import math
import pathlib
import subprocess
import time

root = pathlib.Path(__file__).resolve().parents[1]
ratios = []
for bench in ('arith', 'sieve', 'copy', 'chase', 'hash', 'qsort'):
    commands = [
        ['build/probe-mac', '--stage=4', f'build/{bench}'],
        ['build/pilinux-probe-bench', 'run', '--root', '.', f'/build/{bench}'],
    ]
    samples = [[], []]
    checksum = None
    for attempt in range(5):
        for i in (range(2) if attempt % 2 == 0 else reversed(range(2))):
            start = time.monotonic_ns()
            result = subprocess.run(commands[i], cwd=root, capture_output=True, check=True, timeout=120)
            samples[i].append(time.monotonic_ns() - start)
            if not result.stdout or result.stderr or (checksum is not None and checksum != result.stdout):
                raise SystemExit(f'{bench}: checksum or stderr mismatch: {result.stdout!r}, {result.stderr!r}')
            checksum = result.stdout
    ratio = min(samples[1]) / min(samples[0])
    ratios.append(ratio)
    print(f'{bench:5} {ratio:.3f}x  {checksum.decode().strip()}', flush=True)
print(f'geomean(new/probe stage 4) {math.exp(sum(map(math.log, ratios)) / len(ratios)):.3f}x')
