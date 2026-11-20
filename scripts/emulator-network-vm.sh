#!/usr/bin/env bash
# Refresh the Step 6 native reference when the signed Alpine mirrors move.
set -euo pipefail
archive=${1:?usage: emulator-network-vm.sh ALPINE_ARCHIVE OUT}
out=${2:?}
mkdir -p "$out"
cp "$archive" "$out/alpine.tar.gz"
docker run --rm --pull=never --platform linux/arm64 -v "$(cd "$out" && pwd):/out" \
    alpine@sha256:f59abe656b692d901e184be3445e084786602108599d2a51d229c0f5a48c71bf sh -ec '
    mkdir -p /ref /out/native.indexes
    tar -xzpf /out/alpine.tar.gz -C /ref
    cp -L /etc/resolv.conf /ref/etc/resolv.conf
    chroot /ref /sbin/apk update > /out/native.update
    cp /ref/var/cache/apk/APKINDEX.* /out/native.indexes/
    chroot /ref /sbin/apk add curl=8.23.0-r0 libcrypto3=3.5.9-r1 libssl3=3.5.9-r1 > /out/native.add
    cp /ref/usr/bin/curl /out/native.curl.bin
    cp /ref/usr/lib/libcrypto.so.3 /out/native.libcrypto.so.3
'
