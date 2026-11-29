#!/usr/bin/env python3
"""Compare built aarch64 libc-test functional/regression binaries in one pinned root."""
import collections
import os
import pathlib
import shutil
import subprocess
import sys
import tarfile


# Each entry applies to the static and dynamic binaries. Keep this list tied
# to the scoped libc-test gate (docs/results.md); never suppress the full comparison.
DEFERRED = {
    "src/functional/pthread_mutex_pi": "§3 Futex and time: priority inheritance",
    "src/functional/pthread_robust": "§3 Futex and time: robust lists",
    "src/regression/pthread-robust-detach": "§3 Futex and time: robust lists",
    "src/functional/socket": "§8 Step 6: sockets",
    "src/functional/ipc_msg": "§8 After the goal: SysV IPC",
    "src/functional/ipc_sem": "§8 After the goal: SysV IPC",
    "src/functional/ipc_shm": "§8 After the goal: SysV IPC",
    "src/functional/sem_open": "§8 After the goal: named semaphore mappings",
    "src/regression/sem_close-unmap": "§8 After the goal: named semaphore mappings",
}


def run(argv, **kw):
    return subprocess.run(argv, check=True, **kw)


def main():
    if len(sys.argv) != 4:
        raise SystemExit("usage: check-step5-libc.py ALPINE_ARCHIVE LIBC_TEST_BUILD OUTPUT")
    archive, tests, out = (pathlib.Path(x).resolve() for x in sys.argv[1:])
    out.mkdir(parents=True, exist_ok=False)
    fixtures = []
    names = []
    for suite in ("functional", "regression"):
        bins = sorted((tests / "src" / suite).glob("*.exe"))
        if not bins:
            raise SystemExit(f"no built {suite} executables in {tests}")
        fixtures.extend(bins)
        names.extend(p.relative_to(tests).as_posix() for p in bins)
    fixtures.extend(sorted((tests / "src").glob("*/*.so")))
    (out / "cases").write_text("\n".join(names) + "\n")
    with tarfile.open(out / "tests.tar", "w", format=tarfile.USTAR_FORMAT) as pack:
        for fixture in fixtures:
            pack.add(fixture, "libc-test/" + fixture.relative_to(tests).as_posix())
    shutil.copyfile(archive, out / "alpine.tar.gz")
    store = out / "store"
    store.mkdir()
    with tarfile.open(archive) as root:
        for source, dest in [("./bin/busybox", "busybox"), ("./lib/ld-musl-aarch64.so.1", "musl")]:
            (out / dest).write_bytes(root.extractfile(source).read())
    exe = pathlib.Path("build/store-embed").resolve()
    run([exe, "--install", store, archive, out / "busybox", out / "musl"])
    run([exe, "--copy", store, "/libctest.tar", out / "tests.tar"])
    run([exe, "--run", store, "/", "/bin/busybox", "tar", "-xf", "/libctest.tar"])
    docker_env = dict(os.environ)
    docker_env.setdefault("DOCKER_HOST", f"unix://{pathlib.Path.home()}/.colima/pi-sandbox/docker.sock")
    with (out / "native.tsv").open("w") as result, (out / "native.log").open("w") as errors:
        run(["docker", "run", "--pull=never", "--rm", "--pid", "host",
             "--mount", "type=bind,source=/proc,target=/native/proc,readonly",
             "-v", f"{out}:/inputs:ro", "alpine:3.24", "sh", "-ec", '''
            mkdir -p /native
            tar -xzpf /inputs/alpine.tar.gz -C /native
            tar -xpf /inputs/tests.tar -C /native
            mknod /native/dev/null c 1 3; mknod /native/dev/zero c 1 5
            mknod /native/dev/urandom c 1 9
            mkdir -p /native/dev/shm /native/tmp
            chmod 1777 /native/dev/shm /native/tmp
            while IFS= read -r test; do
                status=0
                timeout -k 2 8 env -i PATH=/bin:/usr/sbin:/usr/bin:/sbin HOME=/root LC_ALL=C \
                    chroot /native /bin/busybox sh -c 'cd /libc-test && exec "$1"' sh "$test" </dev/null >&2 || status=$?
                printf '%s\t%d\n' "$test" "$status"
            done < /inputs/cases
        '''], env=docker_env, stdout=result, stderr=errors, timeout=900)
    if [line.split("\t", 1)[0] for line in (out / "native.tsv").read_text().splitlines()] != names:
        raise SystemExit("native case list differs from the input manifest")
    log_dir = out / "guest"
    log_dir.mkdir()
    totals = collections.defaultdict(float)
    profiles = 0
    with (out / "guest.tsv").open("w") as result:
        for name in names:
            log = log_dir / name.replace("/", "_")
            profile = log.with_suffix(".tsv")
            env = dict(os.environ, PL_WALL_PROFILE=str(profile))
            with log.open("w") as output:
                try:
                    proc = subprocess.run([exe, "--run", store, "/libc-test", "/libc-test/" + name],
                                          env=env, stdout=output, stderr=output, timeout=8)
                    status = proc.returncode
                except subprocess.TimeoutExpired:
                    status = 124
            result.write(f"{name}\t{status}\n")
            result.flush()
            if profile.exists():
                profiles += 1
                for line in profile.read_text().splitlines()[1:]:
                    category, value = line.split("\t")
                    totals[category] += float(value)
    with (out / "guest-profile.tsv").open("w") as report:
        report.write(f"profiles\t{profiles}\n")
        for k, value in sorted(totals.items()):
            report.write(f"{k}\t{value:.6f}\n")
    def failures(filename):
        return {case for case, s in (line.split("\t") for line in (out/filename).read_text().splitlines()) if s != "0"}
    native, guest = failures("native.tsv"), failures("guest.tsv")
    print(f"{len(names)} cases, native failures {len(native)}, guest failures {len(guest)}")
    for prefix, cases in [("native-only", native - guest), ("guest-only", guest - native)]:
        for case in sorted(cases):
            print(prefix, case)
    def stem(case):
        return case.removesuffix(".exe").removesuffix("-static")
    deferred = {case for case in names if stem(case) in DEFERRED}
    if {stem(case) for case in deferred} != DEFERRED.keys():
        raise SystemExit("libc-test input no longer matches the deferred-case list")
    with (out / "deferred.tsv").open("w") as report:
        for case in sorted(deferred):
            report.write(f"{case}\t{DEFERRED[stem(case)]}\n")
    native_in, guest_in = native - deferred, guest - deferred
    print(f"Step 5 gate: {len(names) - len(deferred)} cases, native failures {len(native_in)}, guest failures {len(guest_in)}")
    for prefix, cases in [("gate-native-only", native_in - guest_in), ("gate-guest-only", guest_in - native_in)]:
        for case in sorted(cases):
            print(prefix, case)
    return int(native_in != guest_in)


if __name__ == "__main__":
    sys.exit(main())
