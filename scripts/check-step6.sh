#!/usr/bin/env bash
# Byte comparison, pinned curl corpus, and EVP budget on an aarch64 Alpine VM.
set -euo pipefail
cd "$(dirname "$0")/.."
archive=${1:?usage: check-step6.sh ARCHIVE GUEST_DNS_IP [OUT]}
dns=${2:?supply a DNS server reachable from the Mac}
out=${3:-build/step6/recheck}
image=alpine@sha256:f59abe656b692d901e184be3445e084786602108599d2a51d229c0f5a48c71bf
sha=4b14c18f7e90a063b61462ea1462a5732c154bf6adad594974fe6487cd98a8de
version=3.5.9-r1
curl=8.23.0-r0
body=dl-cdn.alpinelinux.org/alpine/v3.24/releases/aarch64/alpine-minirootfs-3.24.4-aarch64.tar.gz
printf '%s  %s\n' "$sha" "$archive" | shasum -a 256 -c -
mkdir -p "$out"
run=$(cd "$out" && mktemp -d "$PWD/run.XXXXXX")
cp "$archive" "$run/alpine.tar.gz"
mkdir "$run/store" "$run/corpus" "$run/evp-root"
printf 'Step 6 evidence: %s\n' "$run"

docker run --rm --pull=never --platform linux/arm64 -v "$run:/out" -v "$PWD/tests:/src:ro" \
    -e BODY="$body" -e CRYPTO_VERSION="$version" -e CURL_VERSION="$curl" "$image" sh -eu -c '
    uname -a > /out/native.kernel
    mkdir /ref
    tar -xzpf /out/alpine.tar.gz -C /ref
    cp -L /etc/resolv.conf /ref/etc/resolv.conf
    cp /ref/etc/resolv.conf /out/native.resolv
    cp /ref/etc/apk/repositories /out/repositories
    chroot /ref /bin/busybox wget -T 20 -O - "http://$BODY" > /out/native.wget
    chroot /ref /sbin/apk update > /out/native.update
    mkdir /out/native.indexes
    cp /ref/var/cache/apk/APKINDEX.* /out/native.indexes/
    chroot /ref /sbin/apk add "curl=$CURL_VERSION" "libcrypto3=$CRYPTO_VERSION" "libssl3=$CRYPTO_VERSION" > /out/native.add
    chroot /ref /sbin/apk info -v | sort > /out/native.packages
    grep -Fx "libcrypto3-$CRYPTO_VERSION" /out/native.packages
    chroot /ref /usr/bin/curl -fsS --max-time 45 "https://$BODY" > /out/native.curl
    tar -C /ref -cf /out/curl-elf-root.tar bin lib sbin usr/bin usr/lib

    apk add --no-cache build-base "openssl-dev=$CRYPTO_VERSION" "openssl-dbg=$CRYPTO_VERSION"
    cc --version > /out/crypto-compiler.txt
    cc -Wall -Wextra -Werror -O2 /src/step6-crypto.c -lcrypto -o /out/step6-crypto
    find /usr/lib/debug -name libcrypto.so.3.debug -exec cp -L {} /out/ \;
'
tar -xf "$run/curl-elf-root.tar" -C "$run/corpus"
tar -xf "$run/curl-elf-root.tar" -C "$run/evp-root"
cp "$run/step6-crypto" "$run/evp-root/step6-crypto"
python3 scripts/check-step6-census.py "$run/corpus" "$run/libcrypto.so.3.debug" | tee "$run/census.log"
tar -xOzf "$run/alpine.tar.gz" ./bin/busybox > "$run/busybox"
tar -xOzf "$run/alpine.tar.gz" ./lib/ld-musl-aarch64.so.1 > "$run/musl"
build/store-embed --install "$run/store" "$run/alpine.tar.gz" "$run/busybox" "$run/musl"
guest() { build/pilinux-mac run --store "$run/store" "$@"; }
guest --dns "$dns" --log "$run/wget.xlat.log" /bin/busybox wget -T 20 -O - "http://$body" > "$run/guest.wget"
guest --log "$run/update.xlat.log" /sbin/apk update > "$run/guest.update"
guest --log "$run/add.xlat.log" /sbin/apk add "curl=$curl" "libcrypto3=$version" "libssl3=$version" > "$run/guest.add"
guest /sbin/apk info -v | LC_ALL=C sort > "$run/guest.packages"
guest --log "$run/curl.xlat.log" /usr/bin/curl -fsS --max-time 45 "https://$body" > "$run/guest.curl"
for name in wget update add packages curl; do
    cmp "$run/guest.$name" "$run/native.$name"
    shasum -a 256 "$run/guest.$name"
done
cmp "$run/guest.curl" "$run/alpine.tar.gz"
LC_ALL=C ls -1 "$run/native.indexes" > "$run/native.index-list"
guest /bin/busybox sh -ec 'cd /var/cache/apk; printf "%s\n" APKINDEX.*' > "$run/guest.index-list"
cmp "$run/guest.index-list" "$run/native.index-list"
while IFS= read -r index; do
    guest /bin/busybox cat "/var/cache/apk/$index" | cmp - "$run/native.indexes/$index"
    shasum -a 256 "$run/native.indexes/$index"
done < "$run/native.index-list"
for path in usr/bin/curl usr/lib/libcrypto.so.3; do
    guest /bin/busybox cat "/$path" | cmp - "$run/corpus/$path"
done

build/store-embed --copy "$run/store" /step6-crypto "$run/step6-crypto"
guest /bin/busybox chmod 0755 /step6-crypto
for alg in hash-100m sha256 aes-128-gcm; do
    for i in 1 2 3; do
        docker run --rm --pull=never --platform linux/arm64 -v "$run/evp-root:/ref:ro" "$image" \
            chroot /ref /step6-crypto "$alg" > "$run/native.evp.$alg.$i"
        guest --log "$run/evp.$alg.$i.xlat.log" /step6-crypto "$alg" > "$run/guest.evp.$alg.$i"
        diff -u <(head -1 "$run/native.evp.$alg.$i") <(head -1 "$run/guest.evp.$alg.$i")
    done
done
python3 - "$run" <<'PY'
from pathlib import Path
from statistics import median
import sys

run = Path(sys.argv[1])
print('100 MiB SHA-256:', (run / 'guest.evp.hash-100m.1').read_text().strip())
for alg in ('sha256', 'aes-128-gcm'):
    native, guest = [median(float((run / f'{side}.evp.{alg}.{i}').read_text().splitlines()[1])
                            for i in (1, 2, 3)) for side in ('native', 'guest')]
    if not 0 < native or not 0 < guest <= 3 * native:
        raise SystemExit(f'{alg}: timing outside budget ({guest:.6f} s guest, {native:.6f} s native)')
    print(f'{alg}: native {native:.6f} s, guest {guest:.6f} s, {guest / native:.2f}x')
PY
