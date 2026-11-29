#!/usr/bin/env bash
# Two builds of pi-linux on the S24, alternating, in the test app's :linux
# foreground service (it holds a partial wake lock while a command runs). The
# arms are two APKs of the test package that differ only in libpilinux.so,
# swapped with `install -r` so the store in the app's data stays. Every run is
# a cold `go build`, `go test` with a primed cache, BusyBox `bc | bc | md5sum`
# and a Python loop (WORKS in the input's workloads.sh), its output checked.
#
# The phone is the user's own: this installs only the test package, runs no
# activity, sends no key, changes no setting, and clears the test package and
# /data/local/tmp/pi-linux/s24 at the end, whatever the exit.
#
# usage: scripts/check-s24-speed.sh SERIAL INPUT_DIR
#   INPUT_DIR holds a.apk, b.apk (the two arms), pkgs.tar (signed Alpine
#   packages, installed offline), w.tar (the workload sources) and workloads.sh.
#   Made on the Mac: each APK by scripts/build-step3-app.sh in a worktree of its
#   release, with one shared build/step3-app/test.keystore so `install -r` can
#   swap them; pkgs.tar from `apk fetch -R -o /pkgs go python3` in a store of
#   the same Alpine release, tarred as pkgs/; w.tar from tests/s24-speed (small,
#   lib, loop.py, workloads.sh) plus bc.in, lines 284..295 of BusyBox's
#   testsuite/bc.tests with 65536 replaced by 4096 (scripts/check-emulator-bc.sh),
#   tarred as w/.
# Env: QUIET_MS (1000: the user must not have touched the phone this long
#   before each run; 0 waives it), S24_SPEED_PAIRS (2, at least) and
#   S24_SPEED_PAIRS_MAX (3) pairs of arm runs within S24_SPEED_BUDGET seconds
#   of timed runs (840), S24_REQUIRE_UNPLUGGED (1), S24_BATTERY_FLOOR (30),
#   S24_SPEED_RAM_MIB (unset: MemTotal / 8 as every S24 run; an emulator's
#   small MemTotal gives a pool below a cold go test's peak of ~345 MB).
set -euo pipefail
cd "$(dirname "$0")/.."
SERIAL=${1:?usage: check-s24-speed.sh SERIAL INPUT_DIR}
IN=$(cd "${2:?usage: check-s24-speed.sh SERIAL INPUT_DIR}" && pwd)
for f in a.apk b.apk pkgs.tar w.tar workloads.sh; do test -s "$IN/$f" || { echo "missing $IN/$f" >&2; exit 2; }; done
mkdir -p build/s24
OUT=$(mktemp -d "$PWD/build/s24/speed.XXXXXX")
source scripts/step3-device.sh
source "$IN/workloads.sh"
QUIET_MS=${QUIET_MS:-1000}
PAIRS_MIN=${S24_SPEED_PAIRS:-2}
PAIRS_MAX=${S24_SPEED_PAIRS_MAX:-3}
BUDGET=${S24_SPEED_BUDGET:-840}
DEVICE_STAGE_DIR=/data/local/tmp/pi-linux/s24
EMU_VISIBLE=1        # long commands: started as a foreground service, not a broadcast
APP_TIMEOUT=900
device_route() { echo fgs; }   # never an activity on top of what the user has open
T0=$SECONDS
log() { printf '%s +%ds %s\n' "$(date +%H:%M:%S)" $((SECONDS - T0)) "$*" | tee -a "$OUT/speed.log"; }
printf 'Evidence: %s\n' "$OUT"
shasum -a 256 "$IN"/a.apk "$IN"/b.apk "$IN"/pkgs.tar "$IN"/w.tar "$IN"/workloads.sh > "$OUT/inputs.sha256"
git rev-parse HEAD > "$OUT/commit.txt"

# Battery, charger, temperature and thermal status, one line.
cond() {
    "${adb[@]}" shell -T 'dumpsys battery; dumpsys thermalservice' 2>/dev/null | awk '
        /^  level:/ { l = $2 } /^  temperature:/ { t = $2 / 10 }
        /^  (AC|USB|Wireless) powered: true/ { p = "yes" }
        /Thermal Status:/ { s = $3 }
        END { printf "battery=%s%% temp=%sC plugged=%s thermal=%s", l, t, (p ? p : "no"), s }'
}
# Milliseconds since the user last touched the phone; the screen off counts as quiet.
idle_ms() {
    "${adb[@]}" shell -T dumpsys power 2>/dev/null | awk '
        /^[[:space:]]*mWakefulness=/ { if (!w++) awake = ($0 ~ /Awake/) }
        /mLastWakeTime=/ { split($1, a, "="); gsub(/[^0-9]/, "", $2); now = a[2] + $2 }
        /mLastUserActivityTime\(excludingAttention\)=/ { split($1, b, "="); last = b[2] }
        END { if (!awake) print 999999999; else if (now && last) print now - last; else print -1 }'
}
wait_quiet() {
    (( QUIET_MS > 0 )) || return 0
    local waited=0 idle
    while idle=$(idle_ms); (( idle >= 0 && idle < QUIET_MS )); do
        (( waited == 0 )) && log "waiting until the phone is untouched for ${QUIET_MS} ms"
        (( waited >= 600 )) && { log "the phone stayed in use for 10 min; running anyway (marked)"; return 0; }
        sleep 1; waited=$((waited + 1))
    done
}
guard() {
    [[ $("${adb[@]}" get-state 2>/dev/null) == device ]] || { log "STOP: adb lost $SERIAL"; exit 3; }
    local c; c=$(cond)
    if [[ ${S24_REQUIRE_UNPLUGGED:-1} == 1 && $c == *plugged=yes* ]]; then log "STOP: the phone is charging; unplug it ($c)"; exit 4; fi
    local level=${c#battery=}; level=${level%%%*}
    if [[ $level =~ ^[0-9]+$ ]] && (( level < ${S24_BATTERY_FLOOR:-30} )); then log "STOP: battery $level% under the floor"; exit 4; fi
}
linux_cores() {
    "${adb[@]}" shell -T "L=\$(pidof $pkg:linux); [ -n \"\$L\" ] && echo cpuset=\$(cat /proc/\$L/cpuset) || echo cpuset=none" 2>/dev/null | tr -d '\r'
}

previous=$("${adb[@]}" shell -T "pm path --user 0 $pkg" 2>/dev/null | tr -d '\r' || true)
printf '%s\n' "$previous" > "$OUT/previous-apk.txt"
finish() {
    local status=$?
    "${adb[@]}" shell -T "am stopservice $pkg/.LinuxService; am force-stop $pkg" > /dev/null 2>&1 || true
    "${adb[@]}" shell -T "rm -rf $DEVICE_STAGE_DIR" > /dev/null 2>&1 || true
    if [[ ${S24_SPEED_KEEP:-0} != 1 ]]; then "${adb[@]}" shell -T "pm clear --user 0 $pkg" > "$OUT/clear.txt" 2>&1 || true; fi
    log "end: exit $status; $(cond); test package left installed ($(cat "$OUT/installed" 2>/dev/null || echo none)), data cleared, $DEVICE_STAGE_DIR removed"
}
trap finish EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

install_arm() {
    local arm=$1 r
    # adb install fails with a status; the message decides (pipefail is on).
    r=$("${adb[@]}" install --user 0 -r "$IN/$arm.apk" 2>&1 | tr -d '\r' | tr '\n' ' ' || true)
    if [[ $r == *INSTALL_FAILED_UPDATE_INCOMPATIBLE* ]]; then
        # The test package from an earlier session, signed with another key.
        log "uninstalling the earlier test package (other signing key): $("${adb[@]}" uninstall "$pkg" 2>&1 | tr -d '\r' || true)"
        r=$("${adb[@]}" install --user 0 -r "$IN/$arm.apk" 2>&1 | tr -d '\r' | tr '\n' ' ' || true)
    fi
    [[ $r == *Success* && $r != *Failure* ]] || { log "STOP: install $arm: $r"; exit 5; }
    echo "$arm" > "$OUT/installed"
    "${adb[@]}" shell -T "am start-foreground-service -n $pkg/.LinuxService" > "$OUT/hold-$arm.txt" 2>&1
}
close_instance() {
    app_run "$1" service --es op close > /dev/null
    check_result "$1" service null
}
guest() {   # id, then the shell text; fails unless status 0
    local id=$1
    close_instance "$id-before"
    run_guest "$id" service normal /bin/sh -c "$2"
    close_instance "$id-after"
    check_result "$id" service 0
}

# Setup: the store, packages and workloads, untimed.
guard
log "start: $SERIAL $(cond) quiet=${QUIET_MS}ms pairs=${PAIRS_MIN}..${PAIRS_MAX} budget=${BUDGET}s"
"${adb[@]}" shell -T 'getprop ro.build.fingerprint; getprop ro.build.version.sdk; uname -m; getconf PAGE_SIZE; head -3 /proc/meminfo' | tr -d '\r' > "$OUT/device.txt"
"${adb[@]}" shell -T "mkdir -p $DEVICE_STAGE_DIR"
install_arm a
"${adb[@]}" shell -T "pm clear --user 0 $pkg" > /dev/null
"${adb[@]}" shell -T "am start-foreground-service -n $pkg/.LinuxService" > /dev/null 2>&1
source scripts/device-guest.sh
if [[ -n ${S24_SPEED_RAM_MIB:-} ]]; then
    ram_bytes=$((S24_SPEED_RAM_MIB << 20))
    options=(--es cache dual --ez writable true --ez guard true --el ram_bytes "$ram_bytes")
    printf 'ram_bytes=%d (S24_SPEED_RAM_MIB)\n' "$ram_bytes" | tee "$OUT/pool.txt"
fi
APP_TIMEOUT=120 app_run boot service "${options[@]}" --es op bootstrap --ez spool true
fetch_spool boot
check_result boot service null
log "bootstrapped ($(cat "$OUT/pool.txt"))"
stage_guest pkgs service "$IN/pkgs.tar" /pkgs.tar 420
guest pkgs-install 'tar -xf /pkgs.tar -C / && rm /pkgs.tar && apk add -q --no-network --repositories-file /dev/null /pkgs/*.apk && rm -rf /pkgs && go version && python3 --version'
stage_guest work service "$IN/w.tar" /w.tar 420
guest work-unpack 'tar -xf /w.tar -C / && rm /w.tar && ls /w'
log "installed: $(tr '\n' ' ' < "$OUT/pkgs-install.stdout")"
guest prime "$PRIME"
log "primed the go test cache ($(jq -r '.run_ns / 1e9 | floor' "$OUT/prime.json") s)"

# Timed: pairs of arm runs, a b / b a / a b ..., each run of every workload.
printf 'arm\tpair\twork\trun_s\tok\tidle_before_ms\tidle_after_ms\tcond_before\tcond_after\tlinux\n' > "$OUT/speed.tsv"
current=a
timed=0
arm_run() {
    local arm=$1 pair=$2 w v want id idle0 idle1 c0 c1 last ok s start=$SECONDS
    if [[ $arm != "$current" ]]; then install_arm "$arm"; current=$arm; fi
    for w in "${WORKS[@]}"; do
        v=WORK_$w id="$arm-$pair-$w"
        guard; wait_quiet
        idle0=$(idle_ms); c0=$(cond)
        close_instance "$id-before"
        run_guest "$id" service normal /bin/sh -c "${!v}"
        close_instance "$id-after"
        idle1=$(idle_ms); c1=$(cond)
        last=$(tail -n 1 "$OUT/$id.stdout")
        want=EXPECT_$w
        if [[ $w == go_test ]]; then [[ $last == "$EXPECT_go_test_prefix"* ]] && ok=1 || ok=0
        else [[ $last == "${!want}" ]] && ok=1 || ok=0; fi
        jq -e '.rc == 0 and .status == 0' "$OUT/$id.json" > /dev/null || ok=0
        s=$(jq -r '.run_ns / 1e9' "$OUT/$id.json")
        printf '%s\t%s\t%s\t%.2f\t%s\t%s\t%s\t%s\t%s\t%s\n' "$arm" "$pair" "$w" "$s" "$ok" "$idle0" "$idle1" "$c0" "$c1" "$(linux_cores)" >> "$OUT/speed.tsv"
        log "$id: ${s}s ok=$ok idle ${idle0}->${idle1} ms; $c1"
        (( ok )) || log "WRONG OUTPUT $id: $(tail -c 300 "$OUT/$id.stdout") $(tail -c 300 "$OUT/$id.stderr")"
    done
    timed=$((timed + SECONDS - start))
}
pair=0
while (( pair < PAIRS_MAX )); do
    if (( pair >= PAIRS_MIN )); then
        per=$((timed / (2 * pair)))
        (( timed + 2 * per <= BUDGET )) || { log "budget: $timed s timed, another pair needs ~$((2 * per)) s; stopping at $pair pairs"; break; }
    fi
    pair=$((pair + 1))
    if (( pair % 2 )); then arm_run a $pair; arm_run b $pair; else arm_run b $pair; arm_run a $pair; fi
done

python3 - "$OUT/speed.tsv" <<'EOF' | tee "$OUT/summary.txt"
import csv, statistics, sys, collections
rows = list(csv.DictReader(open(sys.argv[1]), delimiter='\t'))
d = collections.defaultdict(lambda: collections.defaultdict(list))
for r in rows: d[r['work']][r['arm']].append((int(r['pair']), float(r['run_s']), r['ok'] == '1'))
print('work      a (median, runs)              b (median, runs)              b/a    paired b-a')
for w, arms in d.items():
    a, b = sorted(arms.get('a', [])), sorted(arms.get('b', []))
    ma = statistics.median(x[1] for x in a); mb = statistics.median(x[1] for x in b)
    pairs = [y[1] - x[1] for x, y in zip(a, b) if x[0] == y[0]]
    bad = sum(not x[2] for x in a + b)
    print(f"{w:9} {ma:7.2f} {[round(x[1],1) for x in a]!s:22} {mb:7.2f} {[round(x[1],1) for x in b]!s:22} {mb/ma:5.3f}  {[round(p,1) for p in pairs]}{'  WRONG OUTPUT x%d' % bad if bad else ''}")
EOF
log "done"
