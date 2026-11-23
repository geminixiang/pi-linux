# Sourced by check-s24.sh after the network checks installed libcrypto in both
# stores. The Step 6 EVP fixture, the same ELF and libcrypto on both arms:
# native through the musl loader in the adb shell, guest in each app process.
crypto=${S24_CRYPTO_ROOT:-build/step6/final/run.IJolvN/evp-root}
evp=$DEVICE_NATIVE_DIR/evp
cmp "$crypto/usr/lib/libcrypto.so.3" "$network_reference/native.libcrypto.so.3"
"${adb[@]}" shell -T "mkdir -p $evp"
for file in lib/ld-musl-aarch64.so.1 usr/lib/libcrypto.so.3 step6-crypto; do
    "${adb[@]}" push "$crypto/$file" "$evp/" > /dev/null
done
"${adb[@]}" shell -T "chmod 755 $evp/ld-musl-aarch64.so.1 $evp/step6-crypto"
APP_TIMEOUT=120
printf 'host\talgorithm\tnative_s\tguest_s\tratio\n' > "$OUT/evp.tsv"
for host in in service; do
    stage_guest "$host-stage-crypto" "$host" "$crypto/step6-crypto" /step6-crypto 493
    for alg in hash-100m sha256 aes-128-gcm; do
        for i in 1 2 3; do
            "${adb[@]}" shell -T "$evp/ld-musl-aarch64.so.1 --library-path $evp $evp/step6-crypto $alg" > "$OUT/$host-native-evp-$alg-$i.stdout"
            run_guest "$host-evp-$alg-$i" "$host" normal /step6-crypto "$alg"
            check_result "$host-evp-$alg-$i" "$host" 0
            # Line 1 is the digest or tag, line 2 the seconds for the fixed work.
            diff -u <(head -1 "$OUT/$host-native-evp-$alg-$i.stdout") <(head -1 "$OUT/$host-evp-$alg-$i.stdout")
        done
        [[ $alg == hash-100m ]] && continue
        python3 - "$OUT" "$host" "$alg" <<'PY' | tee -a "$OUT/evp.tsv"
from pathlib import Path
from statistics import median
import sys

out, host, alg = Path(sys.argv[1]), sys.argv[2], sys.argv[3]
seconds = lambda stem: median(float((out / f'{stem}-{i}.stdout').read_text().splitlines()[1]) for i in (1, 2, 3))
native, guest = seconds(f'{host}-native-evp-{alg}'), seconds(f'{host}-evp-{alg}')
print(f'{host}\t{alg}\t{native:.6f}\t{guest:.6f}\t{guest / native:.2f}')
sys.exit(not 0 < guest <= 3 * native)
PY
    done
    head -1 "$OUT/$host-evp-hash-100m-1.stdout"
done
