# Step 2b: `busybox sh -c 'echo hi | cat'`

Measured on 2026-11-18 with the same Alpine 3.24.4 aarch64 archive and Colima arm64 image as [step 2a](step2a-results.md). The tested code revision is `165664e`.

- **Mac:** `make check` passed 15 kernel tests, 800 native instruction comparisons, the direct/indirect branch safe-point checks, cache-reuse checks, and the freestanding process guest. The process guest checks fork/COW, pipe data and EOF, `dup3`, `wait4`, and delivery of a masked `SIGCHLD` with GP, FP/SIMD and NZCV restored by `rt_sigreturn`.
- **Alpine VM and S24:** the native and translated pipeline both printed `hi\n`, had empty stderr, and exited 0. The VM reference and the Mac translator also finished the 1,000-start loop with no output, exit 0. The S24 passed the same 800 T1 comparisons and event checks; the freestanding process guest matched native stdout, stderr, and status.

## S24 benchmark: minimum of five per mode

The first experiment kept `bench/` unchanged and compared the exact commits before and after the poll (`25cbef6` and `857a053`). The initial integrated 2b build (`86345ab`) was still over budget. All runs were checked against native checksums.

| Bench | Probe stage 4 / native | Before poll / native | After poll / native | Initial 2b / native | After/before poll |
| --- | ---: | ---: | ---: | ---: | ---: |
| arith | 1.009× | 2.440× | 2.468× | 2.431× | +1.1% |
| sieve | 1.890× | 1.910× | 2.180× | 2.140× | +14.1% |
| copy | 4.971× | 4.223× | 3.777× | 4.515× | −10.6% |
| chase | 1.503× | 1.767× | 1.396× | 1.308× | −21.0% |
| hash | 1.046× | 2.639× | 2.639× | 2.602× | 0.0% |
| qsort | 2.198× | 2.362× | 2.483× | 2.474× | +5.1% |
| **Geomean** | **1.789×** | **2.451×** | **2.389×** | **2.414×** | **−2.5%** |

The original `arith` hot loop repeatedly spilled x15; `hash` repeatedly spilled x10–x12, including x11 as the address-changing loop counter. Both are visible in guest disassembly and in the dynamic register profile. The isolated map A/B (`04dd34d` → `7f0db87`, both with polling) cut their respective minima from **2.720 to 1.180 s** and **2.130 to 0.750 s**. All six together went from **2.768× to 2.082×** relative to that run's native minima. `copy` was already the slowest ratio in the frozen probe and remains the slowest; this experiment does not isolate its software-MMU cost. Per-case poll differences changed sign across benchmarks; the aggregate is not evidence that the poll speeds code up.

The final experiment isolated direct linking of in-range conditional branches (`7f0db87` → `165664e`). Both modes kept the revised register map and the poll. The phone's native minima varied between experiments, so compare columns within a run, not between runs.

| Bench | Native (s) | Before conditional chaining (s) | Final (s) | Final / native |
| --- | ---: | ---: | ---: | ---: |
| arith | 1.280 | 1.240 | 1.260 | 0.984× |
| sieve | 0.570 | 1.460 | 1.410 | 2.474× |
| copy | 0.920 | 4.150 | 4.190 | 4.554× |
| chase | 1.430 | 2.020 | 2.000 | 1.399× |
| hash | 1.050 | 1.150 | 1.060 | 1.010× |
| qsort | 1.110 | 2.410 | 2.440 | 2.198× |
| **Geomean** | — | **1.830×** | **1.804×** | **Pass (≤2.0×)** |

## S24 startup: 1,000 external BusyBox `true` runs

The loop calls BusyBox by path, not the shell's `true` builtin. On Android, the native run invokes the extracted musl interpreter directly; inside the guest, `execve` loads it via `PT_INTERP`. Both use the same ELF files. These are minima of five interleaved runs per mode, not median or per-command timing estimates.

| S24 build | Native (s) | Translated (s) | Ratio |
| --- | ---: | ---: | ---: |
| Initial 2b, no reuse | 2.030 | 25.640 | 12.631× |
| Validated exec translation reuse | 2.120 | 9.980 | 4.708× |
| Final (reuse, revised map, conditional chaining) | 3.390 | 8.690 | 2.563× |

The first result triggered the exec reuse work in §8. This is reuse of a bounded idle arena after validation, not concurrent sharing or a page cache. See [design notes](design-notes.md).

## Reproduce

```sh
make check
bash scripts/check-step2b-vm.sh
bash scripts/check-step2b-s24.sh "$S24_SERIAL"
bash scripts/bench-step2b-s24.sh "$S24_SERIAL"
COMPARE_MAP=7f0db87 bash scripts/bench-step2b-s24.sh "$S24_SERIAL" build/step2b-s24/chain
```

The scripts retain samples, checksums, and profiles under `build/`. `probe/` and `bench/` were unchanged. Neither step 2.0 nor step 3 was started.
