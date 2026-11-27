#!/usr/bin/env bash
# The pi-mobile JNI on the S24 through the harness APK (scripts/build-embed-harness.sh).
# Touches only dev.geminixiang.pilinux.embedtest, which it installs, clears, and
# uninstalls at the end; changes no setting, sends no key, starts no activity.
# Usage: scripts/check-embed-s24.sh SERIAL [COLD_RUNS] [WARM_PER_RUN]
set -euo pipefail
cd "$(dirname "$0")/.."
serial=${1:?usage: check-embed-s24.sh SERIAL [COLD_RUNS] [WARM_PER_RUN]}
cold=${2:-10}
warm=${3:-10}
pkg=dev.geminixiang.pilinux.embedtest
adb=(adb -s "$serial")
mkdir -p build/s24
out=$(mktemp -d "$PWD/build/s24/embed.XXXXXX")
echo "evidence: $out"

state() {
    "${adb[@]}" shell -T 'dumpsys battery' > "$out/battery.tmp"
    awk '$1 == "level:" {l=$2} $1 == "temperature:" {t=$2/10} /(AC|USB|Wireless) powered: true/ {p=$1}
         END {printf "battery=%s%% temp=%.1fC charger=%s", l, t, p ? p : "none"}' "$out/battery.tmp"
}

# Idle: screen off, or awake on the launcher. Never run over an app the user has in front.
wait_idle() {
    for _ in $(seq 1 120); do
        if "${adb[@]}" shell -T 'dumpsys power; dumpsys window' 2>/dev/null | awk '
                /mWakefulness=/ { awake = /Awake/ } /mCurrentFocus=/ && index($0, "launcher") { home = 1 }
                END { exit !(!awake || home) }'; then return 0; fi
        sleep 10
    done
    echo "user active for 20 minutes: stop" >&2
    exit 6
}

finish() {
    local status=$?
    uid=$("${adb[@]}" shell -T "dumpsys package $pkg" 2>/dev/null | awk -F'[= ]+' '/^[[:space:]]*(userId|appId)=/ { print $3; exit }')
    if [[ $uid =~ ^[0-9]+$ ]]; then "${adb[@]}" logcat -d --uid "$uid" > "$out/logcat.txt" 2>&1 || true; fi
    "${adb[@]}" shell -T "dumpsys activity exit-info $pkg" > "$out/exit-info.txt" 2>&1 || true
    "${adb[@]}" shell -T "am force-stop $pkg" || true
    "${adb[@]}" uninstall "$pkg" > "$out/uninstall.txt" 2>&1 || true
    "${adb[@]}" shell -T "pm path --user 0 $pkg" > "$out/left.txt" 2>&1 || true
    echo "exit=$status; left installed: $(cat "$out/left.txt" | tr -d '\r' || true)" | tee "$out/finish.txt"
}
trap finish EXIT

[[ $("${adb[@]}" get-state 2>/dev/null) == device ]] || { echo "adb: $serial offline" >&2; exit 3; }
"${adb[@]}" shell -T 'getprop ro.product.model; getprop ro.build.fingerprint; cat /proc/meminfo | head -1' > "$out/device.txt"
"${adb[@]}" install --user 0 -r build/embed-harness.apk > "$out/install.txt"
"${adb[@]}" shell -T "pm clear --user 0 $pkg" >> "$out/install.txt"

run() { # NAME: one instrumentation, the :linux process started fresh
    wait_idle
    "${adb[@]}" shell -T "am force-stop $pkg"
    sleep 3
    local before after
    before=$(state)
    "${adb[@]}" shell -T "timeout 300 am instrument -w -r -e warm $warm $pkg/.Measure" > "$out/$1.txt" 2>&1 || true
    after=$(state)
    printf '%s before: %s after: %s\n' "$1" "$before" "$after" | tee -a "$out/conditions.txt"
    grep -q 'INSTRUMENTATION_RESULT: result=ok' "$out/$1.txt" || { echo "$1 failed:" >&2; cat "$out/$1.txt" >&2; exit 1; }
}

run first        # pm clear above: the first open installs the rootfs and pi-env
for i in $(seq 1 "$cold"); do run "cold$i"; done
"${adb[@]}" shell -T "run-as $pkg du -sk files/linux/store" > "$out/store-size.txt" 2>&1 || true

python3 - "$out" "$cold" <<'EOF'
import re, statistics, sys, pathlib
out, cold = pathlib.Path(sys.argv[1]), int(sys.argv[2])
def results(name):
    r = {}
    for line in (out / f"{name}.txt").read_text().splitlines():
        m = re.match(r"INSTRUMENTATION_RESULT: (\w+)=(.*)", line)
        if m: r[m.group(1)] = m.group(2)
    return r
first = results("first")
runs = [results(f"cold{i}") for i in range(1, cold + 1)]
def med(xs): return f"median {statistics.median(xs):.1f} ms (min {min(xs):.1f}, max {max(xs):.1f}, n={len(xs)})"
lines = [f"first run: installed={first['cold_installed']} install={first['cold_install_ms']} ms "
         f"cold bind+open+hello={first['cold_total_ms']} ms"]
for key in ["cold_total_ms", "cold_bind_ms", "cold_service_open_ms", "cold_native_open_ms", "cold_spawn_ms",
            "cold_hello_after_open_ms", "cold_eof_to_closed_ms", "control_close_to_closed_ms"]:
    lines.append(f"{key}: " + med([float(r[key]) for r in runs]))
warm = [float(x) for r in runs for x in r["warm_ms"].strip("[]").split(", ")]
lines.append("warm open+hello: " + med(warm))
lines.append(f"warm0 native open: " + med([float(r["warm0_native_open_ms"]) for r in runs]))
lines.append(f"hello: {first['hello']}")
lines.append(f"exec: {first['exec_apk']}")
lines.append(f"reopen exec: {first['reopen_exec']}; control close status {first['control_close_status']}, stdout {first['control_close_stdout']}")
lines.append(f"dns servers passed: {first['cold_dns_servers']}")
(out / "summary.txt").write_text("\n".join(lines) + "\n")
print("\n".join(lines))
EOF
