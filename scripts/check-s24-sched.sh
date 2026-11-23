# Sourced by check-s24.sh after both stores are bootstrapped. The same work
# in each process and each hosting state (activity visible, or foreground
# service only), with the cpuset and oom_score_adj Android gave both
# processes while it ran. The visible arm needs the launcher in front.
make build/arith build/step5-stress > "$OUT/fixture-build.log" 2>&1
APP_TIMEOUT=120
for host in in service; do
    stage_guest "$host-stage-arith" "$host" build/arith /arith 493
    stage_guest "$host-stage-stress" "$host" build/step5-stress /step5-stress 493
done
sample() {
    "${adb[@]}" shell -T "for name in $pkg $pkg:linux; do p=\$(pidof \$name); if [ -n \"\$p\" ]; then
        printf '%s\t%s\t' \"\$(cat /proc/\$p/cpuset)\" \"\$(cat /proc/\$p/oom_score_adj)\"; else printf -- '-\t-\t'; fi; done
        p=\$(pidof $pkg${1:+:linux}); for t in /proc/\$p/task/*; do case \$(cat \$t/comm) in pl-*) awk '{ printf \"%s,\", \$39 }' \$t/stat ;; esac; done; echo"
}
printf 'state\thost\twork\tseconds\tresult\tmain_cpuset\tmain_adj\tlinux_cpuset\tlinux_adj\tguest_thread_cpus\n' > "$OUT/sched.tsv"
for state in visible service-only; do
    if [[ $state == visible ]]; then visible=auto; else visible=0; fi
    if [[ $state == visible && $(S24_VISIBLE=auto device_route ui) != ui ]]; then
        echo 'another app is in front: the visible arm is skipped' | tee "$OUT/visible-skipped.txt"
        continue
    fi
    for host in in service; do
        for work in arith-1 arith-2 arith-3 stress; do
            id=$state-$host-$work
            if [[ $work == stress ]]; then argv='["/step5-stress","10"]'; else argv='["/arith"]'; fi
            S24_VISIBLE=$visible app_launch ui "$id" "$host" "${options[@]}" --ez spool true --es argv "$argv"
            sleep "$([[ $work == stress ]] && echo 4 || echo 0.4)"
            where=$(sample "$([[ $host == service ]] && echo linux)")
            app_wait "$id" "$APP_TIMEOUT"
            fetch_spool "$id"
            check_result "$id" "$host" 0
            printf '%s\t%s\t%s\t%s\t%s\t%s\n' "$state" "$host" "$work" "$(jq -r '.run_ns / 1e9' "$OUT/$id.json")" \
                "$(tr '\n' ' ' < "$OUT/$id.stdout")" "$where" | tee -a "$OUT/sched.tsv"
        done
    done
done
