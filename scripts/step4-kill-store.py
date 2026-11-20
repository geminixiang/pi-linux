#!/usr/bin/env python3
"""Kill the translator during a real, offline apk add; reopen with fsck."""
import argparse
import json
import random
import shlex
import shutil
import signal
import subprocess
import tempfile
import time
from pathlib import Path


def run(args):
    rng = random.Random(args.seed)
    command = [str(args.runner), 'run', '--store']
    apk = ['/sbin/apk', *shlex.split(args.apk_args)]
    packages = args.check_package or ['pi-step4-fixture']
    results = args.out / 'kills.jsonl'
    args.out.mkdir(parents=True, exist_ok=True)
    with results.open('x', buffering=1) as evidence, tempfile.TemporaryDirectory(dir=args.out) as scratch:
        store = Path(scratch) / 'store'

        def restore():
            if store.exists():
                shutil.rmtree(store)
            # macOS APFS clones avoid writing a full rootfs for each independent trial.
            subprocess.run(['cp', '-cR', str(args.baseline), str(store)], check=True)

        restore()
        with (args.out / 'control.out').open('wb') as out, (args.out / 'control.err').open('wb') as err:
            subprocess.run([*command, str(store), '--log', str(args.out / 'control.log'), *apk],
                           stdout=out, stderr=err, timeout=args.timeout, check=True)
        subprocess.run([*command, str(store), '/sbin/apk', 'info', '-e', *packages],
                       timeout=15, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        subprocess.run([str(args.runner), 'fsck', str(store)], timeout=15, check=True,
                       stdout=subprocess.DEVNULL)
        print('Unkilled offline apk add and package check passed', flush=True)

        killed = 0
        completed = 0
        attempts = 0
        while killed < args.count:
            attempts += 1
            if attempts > args.count * 2:
                raise RuntimeError('too many subprocesses exited before SIGKILL')
            restore()
            # A uniformly chosen journal length samples different metadata operations
            # independently of startup, and every counted kill sees add mutate the store.
            length = rng.randint(1, args.max_journal)
            journal = store / 'meta/journal'
            start = time.monotonic()
            seen = 0
            with subprocess.Popen([*command, str(store), *apk], stdout=subprocess.DEVNULL,
                                  stderr=subprocess.DEVNULL) as proc:
                try:
                    while proc.poll() is None:
                        seen = journal.stat().st_size
                        if seen >= length:
                            proc.send_signal(signal.SIGKILL)
                            break
                        if time.monotonic() - start > args.timeout:
                            raise TimeoutError(f'apk add made no progress to {length} bytes (saw {seen})')
                        time.sleep(0.0002)
                    code = proc.wait(timeout=5)
                finally:
                    if proc.poll() is None:
                        proc.kill()
            if code == 0:
                completed += 1
                continue
            if code != -signal.SIGKILL or seen < length:
                raise RuntimeError(f'apk unexpectedly exited {code} at journal size {seen}')
            check = subprocess.run([str(args.runner), 'fsck', str(store)], text=True,
                                   capture_output=True, timeout=10)
            evidence.write(json.dumps(dict(trial=killed + 1, target=length, journal=seen,
                                           fsck=check.returncode, stdout=check.stdout.strip(),
                                           stderr=check.stderr.strip())) + '\n')
            check.check_returncode()
            killed += 1
            if killed % 100 == 0:
                print(f'{killed}/{args.count} SIGKILL + fsck; {completed} finished before kill', flush=True)
        print(f'{killed} kills with successful reopen/fsck; {completed} uncounted completions', flush=True)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('baseline', type=Path, help='clean store with local install inputs staged')
    parser.add_argument('out', type=Path)
    parser.add_argument('--runner', type=Path, default=Path('build/pilinux-mac'))
    parser.add_argument('--count', type=int, default=1000)
    parser.add_argument('--seed', type=int, default=20261120)
    parser.add_argument('--max-journal', type=int, default=90000)
    parser.add_argument('--timeout', type=float, default=15, help='seconds allowed to reach the sampled journal length')
    parser.add_argument('--apk-args', default='--repositories-file /dev/null --no-network --allow-untrusted add /fixture.apk')
    parser.add_argument('--check-package', action='append', help='package that must be installed in the control run')
    run(parser.parse_args())
