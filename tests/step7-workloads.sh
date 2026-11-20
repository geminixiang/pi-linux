#!/bin/sh
# Run with the same argv, cwd and clean environment in the StoreFs and VM roots.
set -eu
export PYTHONDONTWRITEBYTECODE=1 GIT_CONFIG_NOSYSTEM=1 GIT_TERMINAL_PROMPT=0
case "$1" in
  python)
    exec python3 -c '
import json, hashlib, threading, subprocess, sqlite3, ssl

def thread_count():
    with open("/proc/self/stat") as stat:
        return int(stat.read().rsplit(")", 1)[1].split()[17])

ready = threading.Event()
t = threading.Thread(target=ready.wait)
t.start()
try:
    assert thread_count() == 2
finally:
    ready.set()
    t.join()
print(hashlib.sha256(b"x").hexdigest()[:8], subprocess.run(["echo", "hi"], capture_output=True, check=True).stdout)
'
    ;;
  tests)
    shift
    # Docker may add many root groups; pi-linux starts with none. Give both
    # the same two so test_chown_gid executes instead of skipping in the guest.
    exec python3 -c 'import os, sys; os.setgroups([0, 1]); os.execv(sys.executable, [sys.executable, "-m", "test", *sys.argv[1:]])' "$@"
    ;;
  git)
    export GIT_AUTHOR_DATE='2026-01-02T03:04:05+0000' GIT_COMMITTER_DATE='2026-01-02T03:04:05+0000'
    git init -q -b main /root/step7-local
    cd /root/step7-local
    printf 'step7\n' > payload
    git add payload
    git -c user.name='Step 7' -c user.email='step7@example.invalid' commit -qm initial
    git log --format='%H %T %s'
    git status --porcelain=v1
    git rev-parse HEAD HEAD^{tree} HEAD:payload
    ;;
  gc)
    cd /root/step7-local
    git gc -q
    exec git cat-file --batch-all-objects --batch-check='%(objectname) %(objecttype)'
    ;;
  clone)
    git clone -q --depth 1 --single-branch --branch test https://github.com/octocat/Hello-World.git /root/step7-remote
    cd /root/step7-remote
    git rev-parse HEAD HEAD^{tree}
    exec git cat-file --batch-all-objects --batch-check='%(objectname) %(objecttype)'
    ;;
  curl) exec curl -fsS --max-time 45 https://dl-cdn.alpinelinux.org/alpine/v3.24/main/aarch64/APKINDEX.tar.gz ;;
  *) exit 2 ;;
esac
