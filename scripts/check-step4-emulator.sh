#!/usr/bin/env bash
# Requires exclusive use of the Step 3 AVD and the saved Step 4 VM reference.
set -euo pipefail
cd "$(dirname "$0")/.."
archive=${1:?usage: check-step4-emulator.sh ARCHIVE [VM_SUITE_RUN]}
reference=${2:-build/step4/followup/scoped/run.PXkkxI}
sdk=${ANDROID_HOME:-$HOME/Library/Android/sdk}
SERIAL=emulator-5554
mkdir -p build/emulator
OUT=$(mktemp -d "$PWD/build/emulator/step4.XXXXXX")
source scripts/step3-device.sh
printf 'Evidence: %s\n' "$OUT"
for input in "$reference"/{testsuite.tar,busyboxconfig,native.fail} \
    build/step4/install-check/run.WHzoG9/native.tree build/step4/apk-vm/{--version,info}.stdout; do
    test -s "$input" || { echo "Missing reference: $input"; exit 1; }
done
printf '4b14c18f7e90a063b61462ea1462a5732c154bf6adad594974fe6487cd98a8de  %s\n' "$archive" | shasum -a 256 -c -
if "$sdk/platform-tools/adb" devices | grep -q '^emulator-5554[[:space:]]'; then
    echo 'emulator-5554 already in use' >&2; exit 1
fi
scripts/build-step3-app.sh "$archive" > "$OUT/apk-build.log" 2>&1
shasum -a 256 build/step3-app/embedded.apk > "$OUT/apk-sha256.txt"
"$sdk/emulator/emulator" -avd pi-linux-step3-16k -port 5554 -no-window -no-audio \
    -no-snapshot -no-boot-anim -memory 2560 > "$OUT/emulator.log" 2>&1 &
emu=$!
cleanup() {
    "${adb[@]}" logcat -d -s pi-linux-test libc AndroidRuntime > "$OUT/app-logcat.txt" 2>&1 || true
    "${adb[@]}" uninstall "$pkg" > "$OUT/uninstall.txt" 2>&1 || true
    "${adb[@]}" emu kill > "$OUT/shutdown.txt" 2>&1 || true
    kill "$emu" 2>/dev/null || true
    wait "$emu" 2>/dev/null || true
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
booted=false
for ((i=0; i<90; i++)); do
    if [[ $("${adb[@]}" shell -T getprop sys.boot_completed 2>/dev/null || true) == 1 ]]; then
        booted=true; break
    fi
    kill -0 "$emu" 2>/dev/null || { tail -40 "$OUT/emulator.log"; exit 1; }
    sleep 1
done
"$booted"
"${adb[@]}" shell -T 'getprop ro.build.fingerprint; getprop ro.build.version.sdk; uname -m; getconf PAGE_SIZE; head -3 /proc/meminfo' | tee "$OUT/device.txt"
[[ $("${adb[@]}" shell -T getconf PAGE_SIZE) == 16384 ]]
"${adb[@]}" uninstall "$pkg" > "$OUT/previous-apk.txt" 2>&1 || true
"${adb[@]}" install build/step3-app/embedded.apk | tee "$OUT/install-apk.txt"
"${adb[@]}" shell -T "pm clear $pkg" | tee "$OUT/clear.txt"
grep -qx Success "$OUT/clear.txt"

source scripts/device-guest.sh
if [[ ${EMU_ORACLES_ONLY:-0} == 1 ]]; then
    source scripts/check-emulator-oracles.sh
    exit 0
fi
device_bootstrap in service

case ${EMU_PHASE:-} in
    stress) source scripts/check-emulator-stress.sh; exit 0 ;;
    step7) source scripts/check-emulator-step7.sh; exit 0 ;;
    kill) source scripts/check-emulator-kill.sh; exit 0 ;;
    cycles) source scripts/check-emulator-cycles.sh; exit 0 ;;
    startup) source scripts/check-emulator-startup.sh; exit 0 ;;
esac
if [[ ${EMU_NETWORK_ONLY:-0} == 1 ]]; then
    source scripts/check-emulator-network.sh
    exit 0
fi

source scripts/check-emulator-busybox.sh
