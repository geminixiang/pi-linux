#!/usr/bin/env bash
# Keep the Linux reference on the pinned native AArch64 VM, never via translation.
set -euo pipefail
cd "$(dirname "$0")/.."
work=${1:-/tmp/pi-linux-design-work}
out=${2:-build/step2b-vm}
archive="$work/alpine-minirootfs-3.24.4-aarch64.tar.gz"
root="$out/rootfs"
mkdir -p "$root"
tar -xpzf "$archive" -C "$root"
start=$(cat scripts/step2b-startup.sh)

DOCKER_HOST="unix://$HOME/.colima/pi-sandbox/docker.sock" docker run --pull=never --rm -i alpine:3.24 sh -ec '
    mkdir /native /results
    tar -xzf - -C /native
    run() {
        label=$1; shift
        status=0
        env -i PATH=/bin:/usr/bin:/sbin:/usr/sbin HOME=/root LC_ALL=C "$@" \
            > /results/native.$label.stdout 2> /results/native.$label.stderr || status=$?
        printf "%s\n" "$status" > /results/native.$label.status
    }
    run pipeline /bin/busybox chroot /native /bin/busybox sh -c "echo hi | cat"
    run startup /bin/busybox chroot /native /bin/busybox sh -c "$1" sh /bin/busybox
    exec tar -cf - -C /results .
' vm "$start" < "$archive" > "$out/native-results.tar"
tar -xf "$out/native-results.tar" -C "$out"

run() {
    local label=$1 status=0; shift
    "$@" > "$out/guest.$label.stdout" 2> "$out/guest.$label.stderr" || status=$?
    printf '%s\n' "$status" > "$out/guest.$label.status"
}
pilinux=(build/pilinux-mac run --root "$root")
run pipeline "${pilinux[@]}" --log "$out/pipeline.log" /bin/busybox sh -c 'echo hi | cat'
for field in stdout stderr status; do diff -u "$out/native.pipeline.$field" "$out/guest.pipeline.$field"; done
printf 'hi\n' | diff -u - "$out/native.pipeline.stdout"
grep -qx 0 "$out/native.pipeline.status"
printf 'VM/Mac BusyBox pipeline: stdout, stderr, status match\n'
run startup "${pilinux[@]}" --log "$out/startup.log" /bin/busybox sh -c "$start" sh /bin/busybox
for flavor in native guest; do
    grep -qx 0 "$out/$flavor.startup.status"
    [[ ! -s "$out/$flavor.startup.stdout" && ! -s "$out/$flavor.startup.stderr" ]]
done
printf 'VM/Mac 1,000 external BusyBox starts: status 0, no output. Results: %s\n' "$out"
