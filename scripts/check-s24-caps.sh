# Sourced by check-s24.sh after both stores are bootstrapped. What the guest
# is told (AT_HWCAP, AT_SYSINFO_EHDR) against what the translator runs.
# S24_VDSO=absent before the loader advertises the vDSO on Android, present after.
vdso=${S24_VDSO:?set S24_VDSO to absent or present}
oracles=${S24_ORACLES:?set S24_ORACLES to the evidence of a passing oracles phase}
make build/vdso-counter build/vdso-clock build/hwcap-absent > "$OUT/fixture-build.log" 2>&1
musl=${S24_VDSO_MUSL:-}
EMU_VISIBLE=1
APP_TIMEOUT=60
for host in in service; do
    # The advertised mask printed by this host's own T1 run (oracles phase).
    advertised=$(sed -n 's/^T1 host HWCAP=.* guest HWCAP=0x\([0-9a-f]*\)$/\1/p' "$oracles/$host-t1.stdout")
    [[ -n $advertised ]]
    for name in vdso-counter vdso-clock hwcap-absent; do
        stage_guest "$host-stage-$name" "$host" "build/$name" "/$name" 493
    done
    run_guest "$host-guest-counter" "$host" normal /vdso-counter
    check_result "$host-guest-counter" "$host" 0
    run_guest "$host-hwcap" "$host" normal /hwcap-absent
    check_result "$host-hwcap" "$host" 0
    printf '%016x\n' "0x$advertised" | cmp - "$OUT/$host-hwcap.stdout"
    worker=$(jq -r .pid "$OUT/$host-hwcap.json")
    for class in s m v; do
        id=$host-absent-$class
        run_guest "$id" "$host" normal /hwcap-absent "$class"
        # Guest SIGILL (4, with or without the core flag) in a host that lives on.
        jq -e --argjson pid "$worker" '.rc == 0 and .pid == $pid and (.status % 128) == 4' "$OUT/$id.json" > /dev/null || {
            jq . "$OUT/$id.json"; exit 1;
        }
    done
    run_guest "$host-after-sigill" "$host" normal /bin/busybox true
    check_result "$host-after-sigill" "$host" 0
    jq -e --argjson pid "$worker" '.pid == $pid and (has("open_ns") | not)' "$OUT/$host-after-sigill.json" > /dev/null
    run_guest "$host-vdso-clock" "$host" normal /vdso-clock
    if [[ $vdso == present ]]; then
        check_result "$host-vdso-clock" "$host" 0
        grep -qx 'vDSO ABI, clocks, fallback and vvar permissions: passed' "$OUT/$host-vdso-clock.stdout"
    else
        check_result "$host-vdso-clock" "$host" 256 # no AT_SYSINFO_EHDR: the fixture stops at discovery
    fi
    if [[ -n $musl ]]; then
        stage_guest "$host-stage-musl" "$host" "$musl" /vdso-musl 493
        run_guest "$host-vdso-musl" "$host" normal /vdso-musl
        check_result "$host-vdso-musl" "$host" 0
        grep -qx "musl clock: passed (vDSO $vdso)" "$OUT/$host-vdso-musl.stdout"
    fi
    printf '%s: guest AT_HWCAP=0x%s, three absent classes raise guest SIGILL, vDSO %s\n' "$host" "$advertised" "$vdso"
done
