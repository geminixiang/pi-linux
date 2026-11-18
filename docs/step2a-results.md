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

All six frozen benchmark ELFs printed the same checksum under both translators. Mac-only sanity ratio (new translator with kernel runner / frozen probe stage 4, minimum of five per runner): arith 2.291×, sieve 1.126×, copy 1.053×, chase 1.111×, hash 1.890×, qsort 1.173×, geometric mean **1.373×**. This compares two translated runners; it is not a native slowdown measurement, does not isolate the register map, and does not predict S24 performance.

## S24

The S24 was reachable after 35 minutes. All 800 T1 comparisons and the separate xlat event checks passed.

| Native comparison | stdout | stderr | Status (both) | Blocks | Bytes | Spawn to exit, min of 5 |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| Android root, `ls /` | 35 matching lines | 6 matching permission errors | 1 | 1,719 | 354,700 | 25.623 ms |
| Alpine minirootfs, native lists the extracted directory | 17 matching lines | empty on both | 0 | 1,621 | 333,344 | 25.818 ms |

The Android-root check initially matched stdout and status but lost stderr. The guest trace showed six calls to syscall 64 returning `ENOSYS`. The CLI regression in `make check` went red before the inherited-stdio `write` fix. Both phone comparisons were then rerun, including stdout, stderr, and status for the timing and profile runs.

`--regprof` (one separate run per root):

- Android root: spilled registers 33,019 / 562,663 references (5.87%).
- Minirootfs: spilled registers 28,575 / 368,747 references (7.75%).

~~~text
Android root:
x0=80267 x1=91006 x2=55246 x3=35918 x4=36246 x5=14172 x6=12790 x7=13823
x8=9539 x9=6338 x10=8151 x11=4174 x12=638 x13=9485 x14=4389 x15=4859
x16=3066 x17=1684 x18=1323 x19=27802 x20=15488 x21=8496 x22=10550 x23=8161
x24=7010 x25=5713 x26=7211 x27=5035 x28=3875 x29=14256 x30=20661 sp=35291

Minirootfs:
x0=48345 x1=66703 x2=32029 x3=23983 x4=30282 x5=10193 x6=10339 x7=11762
x8=5273 x9=5497 x10=5785 x11=2628 x12=284 x13=9447 x14=4249 x15=4859
x16=1151 x17=654 x18=1323 x19=15296 x20=7937 x21=5373 x22=7543 x23=4806
x24=3251 x25=2994 x26=4317 x27=2687 x28=2139 x29=6831 x30=10817 sp=19970
~~~

## Reproduce

```sh
rustup target add aarch64-linux-android
make check
bash scripts/check-step2a-vm.sh /tmp/pi-linux-design-work
make bench build/pilinux-mac
python3 scripts/bench-mac-sanity.py
bash scripts/check-step2a-s24.sh "$S24_SERIAL" /tmp/pi-linux-design-work
```

The VM and S24 scripts keep stdout, stderr, exit status, diagnostics and profiles separately in `build/step2a-{vm,s24}`.
