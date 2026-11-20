#!/usr/bin/env bash
# BusyBox's upstream runtest, with the same pinned Alpine binary in both arms.
set -euo pipefail
cd "$(dirname "$0")/.."
archive=${1:?usage: check-step4-busybox.sh ALPINE_ARCHIVE BUSYBOX_SOURCE BUSYBOX_CONFIG [OUT]}
source=${2:?BusyBox 1.37.0 source tarball required}
config=${3:?Alpine BusyBox configuration required}
out=${4:-build/step4/busybox-check}
printf '4b14c18f7e90a063b61462ea1462a5732c154bf6adad594974fe6487cd98a8de  %s\n' "$archive" | shasum -a 256 -c -
printf '65b29f6085cd79ab5f032d7e4299534a86c3efad240e78c16186a19bf847fcca  %s\n' "$config" | shasum -a 256 -c -
printf '3311dff32e746499f4df0d5df04d7eb396382d7e108bb9250e7b519b837043a4  %s\n' "$source" | shasum -a 256 -c -
mkdir -p "$out"
run=$(mktemp -d "$out/run.XXXXXX")
mkdir "$run/store"
tar -xOzf "$archive" ./bin/busybox > "$run/busybox"
tar -xOzf "$archive" ./lib/ld-musl-aarch64.so.1 > "$run/musl"
tar -xjf "$source" -C "$run" --strip-components 1 busybox-1.37.0/testsuite
COPYFILE_DISABLE=1 tar --format ustar -cf "$run/testsuite.tar" -C "$run" testsuite
build/store-embed --install "$run/store" "$archive" "$run/busybox" "$run/musl"
build/store-embed --copy "$run/store" /testsuite.tar "$run/testsuite.tar"
build/store-embed --copy "$run/store" /bin/.config "$config"
cp "$config" "$run/busyboxconfig"
build/store-embed --run "$run/store" / /bin/busybox tar -xf /testsuite.tar
read -r -d '' suite <<'SCRIPT' || :
export ECHO=/bin/echo LC_ALL=C TZ=UTC SKIP_INTERNET_TESTS=1 bindir=/bin tsdir=/testsuite
cd /testsuite
exec /bin/busybox sh ./runtest
SCRIPT
# Stage inputs before timing. The VM measures only the same guest command.
reference=$(cd "$run" && pwd)
cp "$archive" "$run/alpine.tar.gz"
export DOCKER_HOST="unix://$HOME/.colima/pi-sandbox/docker.sock"
# The Colima VM's procfs is bind-mounted in the chroot. Use the matching
# PID namespace so /proc numbers agree with getpid(), including in pidof.
docker run --pull=never --rm --pid host --mount type=bind,source=/proc,target=/native/proc,readonly \
    -v "$reference:/inputs:ro" alpine:3.24 sh -ec '
    mkdir -p /native
    tar -xzpf /inputs/alpine.tar.gz -C /native
    tar -xpf /inputs/testsuite.tar -C /native
    cp /inputs/busyboxconfig /native/bin/.config
    mknod /native/dev/null c 1 3; mknod /native/dev/zero c 1 5
    mknod /native/dev/full c 1 7; mknod /native/dev/random c 1 8; mknod /native/dev/urandom c 1 9; mknod /native/dev/tty c 5 0
    ln -s /proc/self/fd /native/dev/fd
    ln -s /proc/self/fd/0 /native/dev/stdin; ln -s /proc/self/fd/1 /native/dev/stdout; ln -s /proc/self/fd/2 /native/dev/stderr
    env -i PATH=/bin:/usr/bin:/sbin:/usr/sbin HOME=/root LC_ALL=C \
        /usr/bin/time -p chroot /native /bin/busybox sh -c "$1"
' sh "$suite" >"$run/native.out" 2>"$run/native.err" && native=0 || native=$?
guest_env=()
if [ "${STEP4_PROFILE:-0}" = 1 ]; then guest_env=(env "PL_WALL_PROFILE=$run/guest-profile.tsv"); fi
/usr/bin/time -p ${guest_env[@]+"${guest_env[@]}"} build/store-embed --run "$run/store" / /bin/busybox sh -c "$suite" >"$run/guest.out" 2>"$run/guest.err" && guest=0 || guest=$?
printf 'native=%d guest=%d\n' "$native" "$guest" | tee "$run/status.txt"
for arm in native guest; do
    awk '/^FAIL: /' "$run/$arm.out" | LC_ALL=C sort -u > "$run/$arm.fail"
    printf '%s unique failures=%s real_seconds=%s\n' "$arm" "$(wc -l < "$run/$arm.fail" | tr -d ' ')" \
        "$(awk '/^real / { print $2 }' "$run/$arm.err" | tail -1)"
done
printf 'BusyBox logs: %s\n' "$run"
awk '/^real / { if (NR == FNR) native=$2; else guest=$2 }
     END { if (native > 0 && guest > 0) printf "Guest / native: %.2fx\n", guest/native }' "$run/native.err" "$run/guest.err"
diff -u "$run/native.fail" "$run/guest.fail"
test "$native" -le 1 && test "$guest" -le 1
for arm in native guest; do grep -q '^PASS:' "$run/$arm.out"; done
