#!/bin/sh
# Called inside the Step 8 reference container. Never remove arbitrary roots.
set -eu
root=/timed-install
[ "${1:-}" = "$root" ] || exit 2
if [ -d "$root" ]; then
    umount -l "$root/dev"
    umount "$root/proc" "$root/step8-repo"
    rm -rf "$root"
fi
mkdir "$root"
tar -xzpf /out/alpine.tar.gz -C "$root"
mkdir "$root/step8-repo"
mount -o bind /out/repo "$root/step8-repo"
mount --rbind /dev "$root/dev"
mount -o bind /proc "$root/proc"
chroot "$root" /sbin/apk --repositories-file /step8-repo/repositories --no-network add gcompat libgcc libgcc-static libstdc++ >/dev/null
