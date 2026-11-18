# Step 2a: `busybox ls /`

## Mac and Linux VM — measured 2026-11-18

- `make check` passed the frozen probe tests, seven Rust kernel tests, and **800 T1 comparisons** on Apple Silicon. T1 counts: integer 224, FP 112, SIMD 120, integer memory 128, SIMD memory 80, PC-relative 16, ordered memory 32, system register 48, barriers 24, hints 16. Separate xlat event checks cover exclusives/`CLREX`, split-store precision, alignment, a taken/untaken branch, `SVC`, `BRK`, and `XL_UNDEF`. The Android binaries cross-build under the same gate.
- Census: **0 unknown** out of 174,450 BusyBox words and 92,946 musl words. Musl's one intentional `SIGILL` word is `DC ZVA`, disabled through `DCZID_EL0` and not executed by `ls`.
- The VM and Mac translator produced byte-identical stdout and empty stderr, both exit 0. Both used the Alpine 3.24.4 aarch64 minirootfs, SHA-256 `4b14c18f7e90a063b61462ea1462a5732c154bf6adad594974fe6487cd98a8de`. The `pi-sandbox` reference image was arm64 `alpine:3.24`, image ID `sha256:f59abe656b692d901e184be3445e084786602108599d2a51d229c0f5a48c71bf`. The HostFs-projected resulting tree hash was `fb8095b564e72b6ad76262a348f9712f93833164dc15239f587e3c6b9855545d`; the raw native tree differs in ownership (see [design notes](design-notes.md)).
- `ls` translated **1,617 blocks / 332,848 bytes** without instrumentation; **371,648 bytes** with `--regprof`. The seven spilled registers accounted for **28,575 / 366,899 (7.79%)** of the profile's register references, not 7.79% of instructions. This is a dynamic block-weighted profile, not the static instruction-share metric in design §5.

```
x0=48131 x1=66590 x2=31817 x3=23931 x4=30208 x5=10163 x6=10314 x7=11733
x8=5274 x9=5497 x10=5785 x11=2628 x12=284 x13=9447 x14=4249 x15=4859
x16=1121 x17=642 x18=1323 x19=15138 x20=7835 x21=5288 x22=7440 x23=4726
x24=3201 x25=2944 x26=4290 x27=2668 x28=2101 x29=6798 x30=10713 sp=19761
```

All six frozen benchmark ELFs printed the same checksum under both translators. Mac-only sanity ratio (new translator with kernel runner / frozen probe stage 4, minimum of five per runner): arith 2.292×, sieve 1.129×, copy 1.053×, chase 1.073×, hash 1.842×, qsort 1.174×, geometric mean **1.360×**. This compares two translated runners; it is not a native slowdown measurement, does not isolate the register map, and does not predict S24 performance.

## S24

Pending device availability. No phone T1, native comparisons or spawn-to-exit measurements are claimed here.

## Reproduce

```sh
rustup target add aarch64-linux-android
make check
bash scripts/check-step2a-vm.sh /tmp/pi-linux-design-work
make bench build/pilinux-probe-bench
python3 scripts/bench-mac-sanity.py
bash scripts/check-step2a-s24.sh "$S24_SERIAL" /tmp/pi-linux-design-work
```

The VM and S24 scripts keep stdout, stderr, exit status, diagnostics and profiles separately in `build/step2a-{vm,s24}`.
