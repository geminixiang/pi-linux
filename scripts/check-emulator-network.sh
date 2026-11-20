# Sourced by check-step4-emulator.sh after preparing both writable stores.
body=dl-cdn.alpinelinux.org/alpine/v3.24/releases/aarch64/alpine-minirootfs-3.24.4-aarch64.tar.gz
network_reference=${EMU_NETWORK_REFERENCE:?set EMU_NETWORK_REFERENCE to a matching native run}
make build/step6-network > "$OUT/network-fixture-build.log" 2>&1
APP_TIMEOUT=90
EMU_VISIBLE=1
failed=0
record() {
    local host=$1 name=$2; shift 2
    run_guest "$host-$name" "$host" network "$@" || return 2
    if ! check_result "$host-$name" "$host" 0; then
        printf '%s %s failed\n' "$host" "$name"
        tail -12 "$OUT/$host-$name.stderr"
        failed=1
    fi
}
for host in in service; do
    id=$host-network-probe
    app_run_ui "$id" "$host" --es op network-probe --ez spool true
    fetch_spool "$id"
    check_result "$id" "$host" null
    grep -E 'DNS .*numeric|UDP DNS answer|NETLINK_ROUTE|RTM_GETLINK (sendto|response)' "$OUT/$id.stdout" || true
    stage_guest "$host-stage-network" "$host" build/step6-network /step6-network 493
    record "$host" network-fixture /step6-network
    record "$host" dns /bin/busybox cat /etc/resolv.conf
    record "$host" wget /bin/busybox wget -T 20 -O - "http://$body"
    if ! cmp "$archive" "$OUT/$host-wget.stdout"; then failed=1; fi
    record "$host" update /sbin/apk update
    record "$host" add /sbin/apk add curl=8.23.0-r0 libcrypto3=3.5.9-r1 libssl3=3.5.9-r1
    record "$host" curl /usr/bin/curl -fsS --max-time 45 "https://$body"
    if ! cmp "$archive" "$OUT/$host-curl.stdout"; then failed=1; fi
    for name in update add; do
        if ! diff -u "$network_reference/native.$name" "$OUT/$host-$name.stdout" > "$OUT/$host-$name.diff"; then
            failed=1
        fi
    done
    record "$host" curl-bin /bin/busybox cat /usr/bin/curl
    record "$host" crypto-bin /bin/busybox cat /usr/lib/libcrypto.so.3
    cmp "$network_reference/native.curl.bin" "$OUT/$host-curl-bin.stdout" || failed=1
    cmp "$network_reference/native.libcrypto.so.3" "$OUT/$host-crypto-bin.stdout" || failed=1
    record "$host" indexes /bin/busybox sh -ec 'cd /var/cache/apk; sha256sum APKINDEX.*'
    (cd "$network_reference/native.indexes"; shasum -a 256 APKINDEX.*) > "$OUT/native.indexes"
    if ! diff -u "$OUT/native.indexes" "$OUT/$host-indexes.stdout" > "$OUT/$host-indexes.diff"; then failed=1; fi
done
return "$failed"
