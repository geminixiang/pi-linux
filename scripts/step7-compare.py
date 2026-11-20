#!/usr/bin/env python3
"""Compare regrtest outcome by case and the unprofiled paired install medians."""
import re
import statistics
import sys
from collections import Counter
from pathlib import Path


def outcomes(path):
    output = path.read_text(errors='replace')
    result = re.findall(r'^Result: (.+)$', output, re.M)
    totals = re.findall(r'^Total (?:tests|test files): (.+)$', output, re.M)
    cases = Counter(re.findall(
        r'^([^\n]+? \(test\.[\w.]+\)(?: \([^\n]*\))?) \.\.\. '
        r'(ok|FAIL|ERROR|skipped|expected failure|unexpected success)\b', output, re.M))
    return result, totals, cases


def check(run):
    medians = {}
    for side in ('native', 'guest'):
        times = [float(re.search(r'^real ([0-9.]+)$', (run / f'{side}.install.{i}.time').read_text(), re.M)[1])
                 for i in range(1, 6)]
        medians[side] = statistics.median(times)
        print(f'{side} offline apk add: {times}, median {medians[side]:.2f} s')
    ratio = medians['guest'] / medians['native']
    print(f'install ratio: {ratio:.2f}x (limit 5x)')

    native, guest = [outcomes(run / f'{side}.tests.out') for side in ('native', 'guest')]
    print(f'native Python: {native[:2]}; guest Python: {guest[:2]}')
    for side, left, right in [('native', native, guest), ('guest', guest, native)]:
        diff = left[2] - right[2]
        for (case, outcome), count in sorted(diff.items()):
            print(f'{side}: {case} ... {outcome} ({count})')
    return ratio <= 5 and native == guest and native[0] == ["SUCCESS"] and bool(native[1] and native[2])


if __name__ == '__main__':
    sys.exit(not check(Path(sys.argv[1])))
