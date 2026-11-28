#!/bin/sh
# Runs inside the pinned Alpine image. /out is an isolated evidence directory.
set -eu
cd /out
mode=$1
mkdir /ref

env_run() { chroot /ref /bin/busybox env -i PATH=/bin:/usr/bin:/sbin:/usr/sbin HOME=/root LC_ALL=C "$@"; }
base() { tar -xzpf /out/alpine.tar.gz -C /ref; }
mount_runtime() {
    mount -o bind /dev /ref/dev
    mount -o bind /proc /ref/proc
    mount -t tmpfs tmpfs /ref/dev/shm
}

case "$mode" in
  prepare)
    uname -a > native.kernel
    base
    cp -L /etc/resolv.conf /ref/etc/resolv.conf
    env_run /sbin/apk update > native.update
    env_run /sbin/apk fetch -R -o /var/cache/apk python3 git curl > native.fetch
    prefix=/staging/step7
    mkdir -p "$prefix/packages"
    cp /ref/var/cache/apk/*.apk "$prefix/packages/"
    for pair in main:5773bea6 community:3cace40b; do
        repo="$prefix/${pair%:*}/aarch64"
        mkdir -p "$repo"
        cp "/ref/var/cache/apk/APKINDEX.${pair#*:}.tar.gz" "$repo/APKINDEX.tar.gz"
        for pkg in "$prefix/packages/"*.apk; do ln -s "../../packages/${pkg##*/}" "$repo/${pkg##*/}"; done
    done
    printf '/step7/main\n/step7/community\n' > "$prefix/repositories"
    tar -C /staging -cf /out/stage.tar step7
    ;;
  install|time)
    base
    tar -xpf stage.tar -C /ref
    mount_runtime
    run=${2:-0}
    (cd /ref; time -p chroot . /bin/busybox env -i PATH=/bin:/usr/bin:/sbin:/usr/sbin HOME=/root LC_ALL=C \
        /sbin/apk --repositories-file /step7/repositories --no-network add python3 git curl) \
        > "native.install.$run.out" 2> "native.install.$run.time"
    if [ "$mode" = install ]; then
        umount /ref/dev/shm /ref/dev /ref/proc
        rm -r /ref/step7
        tar -C /ref -cf native.tar .
    fi
    ;;
  workloads)
    tar -xpf native.tar -C /ref
    mount_runtime
    # A non-recursive /dev bind would otherwise hide the VM's working PTYs.
    mount -o bind /dev/pts /ref/dev/pts
    cp -L /etc/resolv.conf /ref/etc/resolv.conf
    cp /src-tests/step7-workloads.sh /ref/step7-workloads.sh
    for work in python git gc clone curl; do
        status=0
        env_run /bin/sh /step7-workloads.sh "$work" > "native.$work.out" 2> "native.$work.err" || status=$?
        printf '%s\n' "$status" > "native.$work.status"
    done
    pkg=python3-tests-3.14.10-r2.apk
    if [ -f "$pkg" ]; then
        cp "$pkg" /ref/
    else
        env_run /usr/bin/curl -fsS --max-time 240 -o "/$pkg" "https://dl-cdn.alpinelinux.org/alpine/v3.24/main/aarch64/$pkg"
        cp "/ref/$pkg" "$pkg.part"
        mv "$pkg.part" "$pkg"
    fi
    printf '%s  %s\n' 628b89eef88ae6e760d52c5e33aeb4fb52da8194def83f4b2ae92dc552ababf0 "$pkg" | sha256sum -c -
    env_run /sbin/apk --repositories-file /dev/null --no-network add "/$pkg" > native.tests-install
    cp /src-tests/step7-python-ignore.txt /ref/step7-python-ignore.txt
    status=0
    env_run /bin/sh /step7-workloads.sh tests -v --ignorefile /step7-python-ignore.txt --randseed 20261120 --timeout 300 \
        test_grammar test_long test_float test_struct test_threading test_subprocess test_os \
        > native.tests.out 2> native.tests.err || status=$?
    printf '%s\n' "$status" > native.tests.status
    ;;
  *) exit 2 ;;
esac
