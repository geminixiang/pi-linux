#!/usr/bin/env bash
# Owns emulator-5554 for the duration of the check. Never targets the phone.
set -euo pipefail
cd "$(dirname "$0")/.."
archive=${1:-/tmp/pi-linux-design-work/alpine-minirootfs-3.24.4-aarch64.tar.gz}
phase=${2:-correctness}
case $phase in
    all) phases=(correctness containment limit) ;;
    correctness|containment|limit) phases=("$phase") ;;
    *) exit 2 ;;
esac
SERIAL=emulator-5554
mkdir -p build/step3-16k-solo
OUT=$(mktemp -d "$PWD/build/step3-16k-solo/run.XXXXXX")
source scripts/step3-device.sh
sdk=${ANDROID_HOME:-$HOME/Library/Android/sdk}
if "${adb[@]}" devices | grep -q '^emulator-5554[[:space:]]'; then
    echo 'emulator-5554 already in use' >&2; exit 1
fi
printf 'Evidence: %s\n' "$OUT"
make check > "$OUT/make-check.log" 2>&1
scripts/build-step3-app.sh "$archive" > "$OUT/apk-build.log" 2>&1
shasum -a 256 "$archive" build/step3-app/{embedded,download}.apk > "$OUT/sha256.txt"
"$sdk/emulator/emulator" -avd pi-linux-step3-16k -port 5554 -no-window -no-audio \
    -no-snapshot -no-boot-anim -memory 2560 > "$OUT/emulator.log" 2>&1 &
pid=$!
cleanup() {
    "${adb[@]}" uninstall "$pkg" > "$OUT/uninstall.txt" 2>&1 || true
    "${adb[@]}" emu kill > "$OUT/shutdown.txt" 2>&1 || true
    kill "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
booted=false
for ((i=0; i<90; i++)); do
    if [[ $("${adb[@]}" shell -T getprop sys.boot_completed 2>/dev/null || true) == 1 ]]; then
        booted=true; break
    fi
    kill -0 "$pid" 2>/dev/null || { tail -40 "$OUT/emulator.log"; exit 1; }
    sleep 1
done
"$booted"
"${adb[@]}" shell -T 'getprop ro.build.fingerprint; getprop ro.build.version.sdk; getconf PAGE_SIZE; head -3 /proc/meminfo' | tee "$OUT/device.txt"
[[ $("${adb[@]}" shell -T getconf PAGE_SIZE) == 16384 ]]
"${adb[@]}" install -r build/step3-app/embedded.apk | tee "$OUT/install-apk.txt"
"${adb[@]}" shell -T "pm clear $pkg" | tee "$OUT/clear.txt"
grep -qx Success "$OUT/clear.txt"
app_run install in --es op install
jq -e '.rc == 0 and .install_source == "asset"' "$OUT/install.json" >/dev/null || { jq . "$OUT/install.json"; exit 1; }
rc=0
scripts/build-step3-fixtures.sh
for selected in "${phases[@]}"; do
    if [[ $selected == correctness ]]; then
        scripts/check-step3-app.sh "$SERIAL" "$OUT" "$archive" || rc=$?
    else
        scripts/measure-step3-s24.sh "$SERIAL" "$OUT" "$selected" "$archive" || rc=$?
    fi
done
"${adb[@]}" shell -T "dumpsys activity exit-info $pkg" > "$OUT/exit-info.txt" || true
"${adb[@]}" logcat -d -b all | grep -E 'libpilinux|pilinux.test|memfd|execmem|execmod' > "$OUT/app-logcat.txt" || true
exit "$rc"
