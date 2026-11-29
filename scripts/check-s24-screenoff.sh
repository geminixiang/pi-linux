# Sourced by check-s24.sh. Screen-off long-run check (docs/results.md): does
# :linux keep foreground priority alone, screen off, for an hour? The service
# owns the run (no activity, client or pipe reader); main is started and then
# killed at minute two. The screen is turned off only after five idle minutes.
loops=${S24_SCREENOFF_LOOPS:-6000000}   # million iterations of the step 3 fixture
window=${S24_SCREENOFF_SECONDS:-3600}
id=screenoff-$(date -u +%Y%m%dT%H%M%S)
[[ $loops =~ ^[1-9][0-9]{0,6}$ && $window =~ ^[1-9][0-9]*$ ]]
scripts/build-step3-fixtures.sh > "$OUT/fixture-build.log" 2>&1
app_run bg-prepare in --es op install
jq -e '.rc == 0 and .install_source == "asset"' "$OUT/bg-prepare.json" > /dev/null
app_stage build/step3-guest files/rootfs/step3/guest
"${adb[@]}" shell -T "am force-stop $pkg"

power() { "${adb[@]}" shell -T 'dumpsys power'; }
wakefulness() { power | awk -F= '/^[[:space:]]*mWakefulness=/ { if (!seen++) print $2 }'; }
# Milliseconds since the last user activity, from the same uptime clock.
idle_ms() {
    power | awk '
        /mLastWakeTime=/ { split($1, a, "="); gsub(/[^0-9]/, "", $2); now = a[2] + $2 }
        /mLastUserActivityTime\(excludingAttention\)=/ { split($1, b, "="); last = b[2] }
        END { if (now && last) print now - last; else print -1 }'
}
waited=0
while [[ $(wakefulness) == Awake ]]; do
    idle=$(idle_ms)
    printf '%s awake, %s ms since user activity\n' "$(date -u +%FT%TZ)" "$idle" | tee -a "$OUT/before-sleep.txt"
    if (( idle >= 300000 )); then
        "${adb[@]}" shell -T 'input keyevent KEYCODE_SLEEP'
        sleep 5
        break
    fi
    (( waited < ${S24_IDLE_WAIT:-3600} )) || { echo 'the phone stayed in use: screen-off check not started' >&2; exit 6; }
    sleep 30; waited=$((waited + 30))
done
state=$(wakefulness)
[[ $state == Dozing || $state == Asleep ]] || { echo "screen is $state, not off" >&2; exit 6; }

"${adb[@]}" shell -T "dumpsys activity exit-info $pkg" > "$OUT/$id.before-exit-info.txt"
"${adb[@]}" shell -T "am broadcast --include-stopped-packages --receiver-foreground -n $pkg/.HeadlessReceiver --ez record_main_pid true" > "$OUT/$id.main-launch.txt"
"${adb[@]}" shell -T "am start-foreground-service -n $pkg/.LinuxService --ez host_owned_background true --es id $id --ei loops $loops" > "$OUT/$id.launch.txt"
copy_file() {
    if "${adb[@]}" shell -T "run-as $pkg cat files/background/$1" > "$OUT/$1.incoming" 2> /dev/null &&
            jq -es 'length > 0 and all(.[]; type == "object")' "$OUT/$1.incoming" > /dev/null 2>&1; then
        mv "$OUT/$1.incoming" "$OUT/$1"
    else
        rm -f "$OUT/$1.incoming"; return 1
    fi
}
start=$SECONDS killed=0 gone=0 awake=0 awake_since=0 outcome="no result within $window s"
printf 'utc\tseconds\twakefulness\tmain_pid\tmain_adj\tlinux_pid\tlinux_adj\tbattery\tlinux_cpu_ticks\n' > "$OUT/$id.timeline.tsv"
while (( SECONDS - start < window )); do
    sample=$("${adb[@]}" shell -T "for name in $pkg $pkg:linux; do p=\$(pidof \$name); if [ -n \"\$p\" ]; then
            printf '%s\t%s\t' \$p \$(run-as $pkg cat /proc/\$p/oom_score_adj 2>/dev/null || echo '?'); else printf -- '-\t-\t'; fi; done
        printf '%s\t' \$(dumpsys battery | awk '\$1 == \"level:\" { print \$2; exit }')
        p=\$(pidof $pkg:linux); if [ -n \"\$p\" ]; then awk '{ print \$14 + \$15 }' /proc/\$p/stat; else echo -; fi") || sample=$'?\t?\t?\t?\t?\t?'
    printf '%s\t%d\t%s\t%s\n' "$(date -u +%FT%TZ)" $((SECONDS - start)) "$(wakefulness || echo '?')" "$sample" >> "$OUT/$id.timeline.tsv"
    copy_file "$id.heartbeat.jsonl" || true
    if copy_file "$id.json"; then outcome=result; break; fi
    if (( !killed && SECONDS - start >= 120 )); then
        # Only cached processes of the test package die: main, not the foreground service.
        "${adb[@]}" shell -T "am kill $pkg" > "$OUT/$id.am-kill.txt" 2>&1 || true
        killed=1
    fi
    if [[ $(cut -f6 <<< "$(tail -1 "$OUT/$id.timeline.tsv")") == - ]]; then gone=$((gone + 1)); else gone=0; fi
    # Awake this long in a row (two minutes unless S24_SCREENOFF_AWAKE_SECONDS
    # says otherwise): the user has the phone, this is not a screen-off run.
    # Shorter looks at the phone stay in the run and are counted as awake samples.
    if [[ $(cut -f3 <<< "$(tail -1 "$OUT/$id.timeline.tsv")") == Awake ]]; then
        (( awake )) || awake_since=$SECONDS
        awake=1
    else
        awake=0
    fi
    if (( awake && SECONDS - awake_since >= ${S24_SCREENOFF_AWAKE_SECONDS:-120} )); then outcome='the phone was in use'; break; fi
    if (( gone >= 2 )); then outcome='host disappeared'; break; fi
    sleep 15
done
printf '%s\n' "$outcome" | tee "$OUT/$id.outcome.txt"
"${adb[@]}" shell -T "dumpsys activity exit-info $pkg" > "$OUT/$id.exit-info.txt"
"${adb[@]}" shell -T "pidof $pkg; pidof $pkg:linux; true" > "$OUT/$id.final-pids.txt"
# A run that outlasts the window is stopped here; the screen stays as it is.
"${adb[@]}" shell -T "am force-stop $pkg"
awk -F'\t' 'NR > 1 { n++; if ($3 != "Dozing" && $3 != "Asleep") awake++; if ($7 != 200) low++ }
    END { printf "samples=%d not_screen_off=%d linux_adj_not_200=%d\n", n, awake, low }' "$OUT/$id.timeline.tsv" | tee "$OUT/$id.summary.txt"
[[ $outcome != 'host disappeared' && $outcome != 'the phone was in use' ]]
