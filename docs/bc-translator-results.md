# Isolated BusyBox `bc`: indirect-cache aliasing

The pinned `bc` parse pipeline reproduces on the Apple M4 Mac, but the **84× emulator ratio does not**. The largest actionable translator cost was repeated misses in the existing **per-task indirect-target cache**, not a shortage of translated blocks. The change resizes that direct-mapped cache from 64 to 512 entries and folds the next nine instruction-address bits into the index. It adds one `EOR` on the hit path and 7 KiB per task, not per process or arena. Full tags, safe-point polling, publication and invalidation are unchanged. No return predictor or per-branch inline cache was added.

## Reproduction and hotspot

Used the same BusyBox and musl from the pinned [Alpine 3.24.4 rootfs](step6-results.md#inputs-and-rerun), the exact `bc parsing of numbers` input extracted by [`check-emulator-bc.sh`](../scripts/check-emulator-bc.sh), and the reduced case with 4,096 instead of 65,536. Both arms run the same shell pipeline and compare the digest; the full digest is `465d8c01308d0863b6f5669e8a1c69fb`. Native executes the pinned binaries in the aarch64 Alpine VM, with timing inside the container after setup. The guest uses StoreFs on macOS, with timing around the CLI including open/close. No emulator ran. The baseline was `7114d86`.

On the full baseline, native took 10.13 s and the profiled Mac run took 120.65 s. The guest wall sampler reported 71.00 s in generated code and assembly entry/exit, 22.25 s acquiring the kernel lock, 19.84 s in other kernel work, 2.56 s in dispatcher C, and 8 ms translating new blocks. It measured zero mm stops and zero CODE-bit prepare/write events. The `translated_code` bucket covers `xl_enter`/`xl_leave`: it is not all guest arithmetic.

A separate instrumented reduced case recorded branch source, target and the evicted tag, plus a map of published host PCs back to guest instructions. Of **171,012,581** indirect-cache misses, **130,611,630 (76.4%)** were attributed to `RET`. Only **8,135** of 172.4 million lookups missed the block table. There were also roughly 1.38 million `SVC` exits, 469 guest memory faults, 14,986 ordinary MMU helper calls and zero split accesses; 10.39 million ordered/atomic helpers are counted separately. These are execution counts, not sampled wall times.

| Example hot edge | Guest instruction | Target vs evicted tag | Misses for that edge/tag pair |
| --- | --- | --- | ---: |
| musl `0x7000028c00` | `RET` from an allocator subroutine | return `0x7000029034` vs `free` entry `0x7000028634` | 16,961,178 |
| BusyBox `0x10000073cc` | `BR x17` in `free@plt` | `free` entry `0x7000028634` vs return `0x7000029034` | 14,186,418 |
| BusyBox `0x1000008d24` | `RET` in the `realloc` wrapper | `0x100000f0a4` vs `0x100000f3a4` | 3,319,258 |

The old `(target >> 2) & 63` assigns both musl targets slot 13. Each miss re-enters the dispatcher despite already having translated code, paying full GP and FP/SIMD save/restore. In a separate host-PC sample, the hot JIT blocks included BusyBox `0x100000ee20` (two pair stores and epilogue), musl `0x700002a1b0` (allocator store and epilogue), BusyBox `0x1000008cfc` (`malloc` wrapper epilogue), and `0x100000ea1c` (digit subtraction loop). Samples also landed inside `xl_leave`. This is allocator- and branch-heavy work with many inline guest memory checks, not one slow arithmetic opcode.

| Existing cache variant | Indirect misses, reduced run | Change from baseline |
| --- | ---: | ---: |
| 64 entries, low bits | 171,012,581 | — |
| 64 entries, XOR fold | 135,901,919 | −20.5% |
| 256 entries, XOR fold | 60,443,372 | −64.7% |
| 512 entries, XOR fold | 34,428,065 | −79.9% |

The two musl targets now index different slots. Other collisions remain; the fold alone mostly moves those collisions once the working set exceeds what 64 entries can hold. The temporary probes are not in the production binary.

## Timings after the fix

All digests still match the native VM. Timed guest arms use frozen uninstrumented binaries; the full pair is a single repeat. Native times below are from the earlier VM reproduction, not a concurrent measurement.

| Mac guest workload | Before | After |
| --- | ---: | ---: |
| Full pipeline | 110.46 s | **77.56 s** (−29.8%; 7.66× the 10.13 s VM reference) |
| Reduced pipeline, median of three interleaved pairs | 6.33 s | **4.63 s** (−26.9%) |
| 1,000 × `busybox true`, median of five interleaved pairs | 0.25 s | 0.29 s (overlapping ranges; not evidence of no cost) |

In the separate full profiled repeats, the sampler's generated-code/entry-exit bucket went from 71.00 to 37.82 s, and dispatcher C from 2.56 to 0.65 s. Kernel-lock acquisition still took 20.17 s of 76.92 s (22.25 s of 120.63 s before). These are different samples, not a per-instruction cycle accounting. Reducing collision exits makes this workload faster but does not establish 5× parity. The remaining time is not all returns or dispatcher lookups.

Beyond this fix, [FEX's lookup cache](https://github.com/FEX-Emu/FEX/blob/main/FEXCore/Source/Interface/Core/LookupCache.h) refills a lock-free first-level lookup from a lower-level guest-to-host map (its optional second level is off by default in [FEX-2604](https://github.com/FEX-Emu/FEX/releases/tag/FEX-2604)). [Box64's documented `DYNAREC_CALLRET`](https://github.com/ptitSeb/box64/blob/main/docs/USAGE.md) can skip the jump table on suitable call/return paths, with modes that handle modified targets and live-block reclamation. Neither mechanism is used here. The existing [two-exit-depth design](design.md#the-boundary) already describes a cheaper lookup-hit path, but the current translator still saves all vector registers on a miss. No further architecture change was attempted.

## Verification

The T1 regression uses a `BR` and a `RET` to targets 512 instruction words apart. The second trip now runs through both in a single translator entry with the same PC, status and NZCV. The original binary failed that entry-count assertion; `make check` passes with the fix (including Mac T1, the publication test, and Android cross-build). The Step 3 test APK, including its JNI oracle, also cross-builds. The S24 and emulator effect is unmeasured.

Raw evidence: `build/bc-worktree/build/bc/` (`run-baseline.sh`, `pipeline.sh`, `bc*.native.*`, `bc.wall.tsv`, `bc-xor512.wall.tsv`, `bc.baseline.sample`, `edge-instrumentation.patch`, `size-instrumentation.patch`, `reduced*-breakdown.txt`, `quiet-*.{out,time}`, `regression-red.log`, `make-check.log`).
