# Sourced by check-s24.sh after the instruction oracles. Native MRS of
# CNTFRQ_EL0/CNTVCT_EL0 in both app processes, each core pinned in turn.
for host in in service; do
    id=$host-counter
    app_launch ui "$id" "$host" --es op counter --ez spool true
    app_wait "$id" "$DEVICE_ORACLE_TIMEOUT"
    fetch_spool "$id"
    grep '^counter' "$OUT/$id.stdout" | tail -1
    check_result "$id" "$host" null
done
