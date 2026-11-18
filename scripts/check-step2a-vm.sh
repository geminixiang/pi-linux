#!/usr/bin/env bash
# Requires the already pulled alpine:3.24 image in colima's pi-sandbox profile.
set -euo pipefail
cd "$(dirname "$0")/.."
work=${1:-/tmp/pi-linux-design-work}
out=${2:-build/step2a-vm}
mkdir -p "$out"
archive="$work/alpine-minirootfs-3.24.4-aarch64.tar.gz"
root="$out/rootfs"
mkdir -p "$root"
tar -xpzf "$archive" -C "$root"
build/pilinux-mac census "$root/bin/busybox" "$root/lib/ld-musl-aarch64.so.1" | tee "$out/census.txt"

# Use exactly the same archive, rather than the container's mutable root.
sock="unix://$HOME/.colima/pi-sandbox/docker.sock"
DOCKER_HOST="$sock" docker run --pull=never --rm -i alpine:3.24 sh -ec '
    mkdir /native /results
    tar -xzf - -C /native
    status=0
    env -i PATH=/bin:/usr/bin:/sbin:/usr/sbin HOME=/root LC_ALL=C \
        /bin/busybox chroot /native /bin/busybox ls / \
        > /results/native.stdout 2> /results/native.stderr || status=$?
    printf "%s\n" "$status" > /results/native.status
    tar -cf /results/native-tree.tar -C /native .
    exec tar -cf - -C /results native.stdout native.stderr native.status native-tree.tar
' < "$archive" > "$out/native-results.tar"
tar -xf "$out/native-results.tar" -C "$out"

translated=0
build/pilinux-mac run --root "$root" --log "$out/guest.log" /bin/busybox ls / \
    > "$out/guest.stdout" 2> "$out/guest.stderr" || translated=$?
printf '%s\n' "$translated" > "$out/guest.status"
for field in stdout stderr status; do diff -u "$out/native.$field" "$out/guest.$field"; done
grep -qx 0 "$out/native.status"
build/pilinux-mac run --root "$root" --stats --regprof --log "$out/profile.log" /bin/busybox ls / \
    > "$out/profile.stdout" 2> "$out/profile.stats"
diff -u "$out/native.stdout" "$out/profile.stdout"
tar --format ustar --no-xattrs -cf "$out/guest-tree.tar" -C "$root" .
# HostFs reports every uid/gid as 0; retain the unprojected native manifest too.
python3 scripts/step2a-tree-manifest.py "$out/native-tree.tar" > "$out/native.raw.tree"
python3 scripts/step2a-tree-manifest.py --hostfs "$out/native-tree.tar" > "$out/native.tree"
python3 scripts/step2a-tree-manifest.py --hostfs "$out/guest-tree.tar" > "$out/guest.tree"
diff -u "$out/native.tree" "$out/guest.tree"
shasum -a 256 "$out/guest.tree" | tee "$out/tree.sha256"
printf 'VM busybox ls /: stdout, stderr, status and HostFs-projected tree match in %s\n' "$out"
