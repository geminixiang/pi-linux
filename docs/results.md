# Measurements, findings, and limits

For designs and ongoing work, see [design.md](design.md), [kernel-lock.md](kernel-lock.md), [page-cache.md](page-cache.md), [code-invalidation.md](code-invalidation.md), and [translation-cost.md](translation-cost.md). For capability limits, see [boundary.md](boundary.md); for JNI startup timings, see [embedding.md](embedding.md).

The measurements use these hosts:
- The S24 is a Samsung Galaxy S24 (Snapdragon 8 Gen 3, 4 KiB host pages, 39-bit user VA, `MemTotal` 6.95 GiB, default pool 889 MiB, Android 16/17).
- The Mac runs macOS on an Apple M4 with 16 KiB host pages. Its native reference is `alpine:3.24` (Alpine 3.24.4 aarch64) in a local Linux aarch64 VM.
- The 16 KiB emulator is an Android 36.1 arm64 AVD (`MemTotal` 2.44 GiB, default pool 312 MiB). Emulator timings do not predict S24 timings.

---

## Translator

### Feasibility probe (S24, 2026-11-18)

Six freestanding integer benchmarks (`arith`, `sieve`, `copy`, `chase`, `hash`, `qsort`) ran natively and under `probe/` on the S24 (minimum of 5 runs per mode; gate: geometric mean ≤ 3× native).

| Stage / change | Geomean vs native (S24) | Key finding |
| --- | ---: | --- |
| Stage 1 (exit every block), then Stage 2 (direct chaining), Stage 3 (inline TLB), and Stage 4 (indirect cache) | 8.85×, 5.09×, 2.62×, and 2.61× | `copy` ran 15.69× native because `src`/`dst` were 4 MiB (1,024 pages) apart and collided in the 256-entry direct-mapped TLB (48.5% hit rate). |
| + TLB index XOR (`(vpn ^ (vpn >> 8)) & 255`) | 2.24× | The `copy` TLB hit rate rose to 99.93%. Misses fell from 1.51 B to 1.97 M and `copy` ran at 5.15× native instead of 15.69×. |
| + Hot register remap | **1.80×** | Moving hot registers out of spill cut `arith` from 3.18× to 1.01×. Passed the ≤ 3× gate; `copy` (5.07×) remained dominated by the inline software-MMU check. |

### Register map, safe-point poll, and conditional chaining (S24, 2026-11-18)

- **Static vs dynamic register use.** The pre-step-2 static register map spilled `x10–x15, x18` (1.6% of static BusyBox+musl instructions), but dynamic profiling of `bench/` showed `arith` repeatedly spilling `x15` and `hash` spilling `x10–x12`. Remapping guest `x10–x12, x15` to host `x25–x28` (spilling `x13, x14, x18, x25–x28`) cut the S24 benchmark geomean from 2.77× to 2.08×. Later dynamic counts ([translation-cost.md](translation-cost.md)) showed Go heavily uses `x27` and `x28` (both spilled), costing ~4% of translated-code time.
- **Safe-point poll and direct conditional chaining.** Adding the safe-point poll at backward direct and indirect branches stayed within noise on the S24 benchmarks; directly chaining in-range conditional branches brought the full translator to **1.804×** native on the S24. This met the ≤ 2.0× gate.
- **Exec arena reuse.** 1,000 × `busybox true` initially ran at **12.63×** native on the S24 without cache reuse (crossing the 10× trigger). Validated reuse of an idle arena brought it to **4.71×** (and **2.56×** with the revised register map and conditional chaining).

### Dual-view code arenas and conditional entry `ISB` (2026-11-20)

- **Dual views.** Android `memfd_create` (S24 and 16 KiB emulator, both app process and `:linux`) and Darwin `mach_vm_remap` both map separate RW and RX views of one arena; POSIX `shm_open` on macOS maps `PROT_EXEC` but faults on execution. The translator no longer switches pages from RW to RX with `mprotect`. Before the switch was removed, whole-arena `mprotect` was 43% of BusyBox suite wall time on the Mac (321.6 to 182.3 s after scoping `mprotect`).
- **Concurrent `B` patch stress.** 1,000,000 live `B` rewrites with concurrent readers passed on Mac, 16 KiB emulator, and S24 (app process and `:linux`), as did publication-pause tests under ThreadSanitizer.
- **Conditional entry `ISB`.** Executing `ISB` unconditionally on `xl_enter` regressed the Mac BusyBox suite from 5.85× to 6.95× native (+65.6 s in `xl_enter`). Gating `ISB` on an arena publication generation recovered it to 5.34× (within 1.0 s of omitting `ISB`).

### Indirect-target cache and shallow probe (2026-11-21)

- **512-entry XOR-folded indirect cache.** The BusyBox `bc | bc | md5sum` pipeline suffered severe indirect-cache aliasing in the 64-entry low-bit cache (76% of 171 M misses were `RET` colliding with PLT entries at slot 13). Expanding the per-task cache to 512 entries with XOR folding cut misses by **80%** and cut Mac full `bc` wall time from 110.5 to **77.6 s** (−30%).
- **Shallow first-slot probe (`xl_indirect`).** Probing the block table's first hash slot in assembly avoided **71%** of full indirect exits in a cold Go build on the Mac (303.7 M to 89.0 M) and cut dispatcher C time from 1.52 to 0.48 s, but profiled wall time stayed at 38.72 vs 38.76 s because the probe ran in generated code. Walking the full probe chain ([translation-cost.md](translation-cost.md) §4.5) was built on 2026-11-29 (below).

### Page-granular code invalidation (2026-11-21)

- On the Mac, whole-arena flushes on V8 JIT writes caused 226 flushes and 89% byte-identical file-block repeats in `npm install`. Switching to page-granular retirement (variant B, [code-invalidation.md](code-invalidation.md)) cut Mac `npm install` from **8.07 to 2.96 s** (22.2× to 8.3× VM), whole flushes from 226 to 9, and `node -e` from 0.31 to 0.24 s.
- **Still-open limit (32 MiB arena cap).** All 9 remaining flushes in `npm install` (8 on S24) were from filling the 32 MiB arena reservation, leaving 65% same-process repeats. An uncommitted 128 MiB experiment eliminated flushes (0.3% repeats, 2.9 to 2.2 s) at the cost of 78.5 MiB code + 47.6 MiB metadata in `node`. Raising the cap remains open.
- No workload reached the `retired > max(live, 1 MiB)` bound, so hole reuse stays unbuilt.

### Instruction oracle and complete baseline SIMD/FP decoder (2026-11-27)

- The T1 instruction tests pass on Mac, 16 KiB emulator, and S24 (app process and `:linux`) across integer, FP, SIMD, memory, structure, AES, PMULL, SHA-1/2/512, CRC32, and LSE classes. Guest `AT_HWCAP` on the S24 equals `0x2001fb` (matching tested classes); unadvertised SHA3, SM4, and SVE instructions deliver guest `SIGILL` without harming the host.
- **Whole-space SIMD/FP sweep.** Sweeping all 2.6 M Armv8.0-A SIMD/FP encodings against `llvm-objdump --mcpu=cortex-a53` eliminated all 83,469 missing encodings (including 21,621 in `libvips`) and fixed 8,165 over-accepted `TBL`/`TBX` encodings (`op2 != 0`). Only 124 `FCMP`/`FCMPE #0.0` forms with nonzero SBZ `Rm` remain rejected on purpose.
- **Decoder dispatch table.** Replacing linear leaf scan with a 256-entry lookup by bits 28..21 cut decoding of `libpython` from 126 ns/word to **26 ns/word** with identical classification over 30.9 M words.
- **Where translated code time goes.** 69% of executed host words (39% of Go time, 52% of `bc` time on Mac) were the inline software-MMU check (~15.7 host words per access) before the changes below. See [translation-cost.md](translation-cost.md).

### Cheaper inline check, larger TLB, and a chain-walking indirect exit (Mac, 2026-11-29)

[translation-cost.md](translation-cost.md) §4.1, §4.3 and §4.5(a), one commit each; counts and profile shares in its §7. Quiet runs of frozen runners alternating (A-B, B-A, A-B), Mac M4, 889 MiB pool, the Step 8 Go store (cold `go build`, `go test` of the Step 8 package), the `bc | bc | md5sum` pipeline, a Python loop (`s+=i*i%7`, 12 M iterations) and a `node -e` loop (10^8 iterations) in a store with Python and Node. Seconds, three runs each, change of the medians. **Mac; the S24 follows in the next section.**

| Workload | Before | 4.1: one compare per access | Change |
| --- | ---: | ---: | ---: |
| `go build` | 29.84, 30.00, 36.71 | 24.77, 27.25, 31.82 | −9% |
| `go test` | 35.21, 34.44, 34.96 | 32.08, 30.23, 30.38 | −13% |
| `bc` pipeline | 58.13, 68.15, 67.62 | 52.32, 47.91, 50.24 | −26% |
| Python loop | 10.65, 11.45, 10.46 | 8.65, 10.24, 8.64 | −19% |
| `node -e` loop | 9.35, 10.04, 9.15 | 8.69, 9.32, 8.63 | −7% |

| Workload | 4.1 | + 4.3: 2,048 TLB slots | + 4.5(a): probe chain | 4.1 compared with all changes |
| --- | ---: | ---: | ---: | ---: |
| `go build` | 32.23, 24.14, 24.23 | 24.93, 25.15, 22.52 | 24.26, 21.59, 21.79 | −10% |
| `go test` | 37.19, 28.26, 29.20 | 26.35, 28.45, 27.30 | 26.37, 26.06, 25.11 | −11% |
| `bc` pipeline | 49.77, 47.92, 48.47 | 48.58, 48.94, 48.52 | 48.87, 48.93, 47.93 | +1% |
| Python loop | 8.68, 8.61, 8.65 | 6.04, 5.97, 5.94 | 5.27, 5.06, 5.01 | −42% |
| `node -e` loop | 9.20, 8.49, 8.48 | 8.39, 8.45, 8.29 | 8.42, 9.17, 8.31 | −1% |

The first round of the second table ran while another agent's gates loaded the Mac (load 7–10); the second and third were quiet (load below 4). By step, the Python loop gained from 4.3 (528 M TLB refills to 0.1 M: its heap spans more than the old TLB's 1 MiB) and from 4.5 (24 M full exits to none); Go gained from both in the profile (translated code 17.2 s, then 14.4 s, then 13.7 s) but its wall medians moved +3% and −13% in this noise. `bc` and `node -e` were already inside the old TLB and the first probed slot. Gates at each step: `make check` (T1 now sweeps 4,968 accesses around a page end with the next page writable, read-only and absent, and has fixtures for TLB neighbours and a colliding block-table slot), BusyBox 13 = 13 failures, libc-test 12 = 12, the Step 7 tree equal, the ten-minute stress and the 300 s fault race with the pool audit.

### Larger TLB and probe chain on the S24 (2026-11-29)

4.3 and 4.5(a) of the section above, on the phone: v0.1.2 (`1bc9fbb`, which already has 4.1) against v0.1.3 (`c99c08e`); the kernel commits between them changed no hot path. Two APKs of the test app that differ only in `libpilinux.so` (the release builds, `e0695a68…` and `5727d087…`), swapped with `install -r` so one store serves both, every command in the `:linux` foreground service, which holds a partial wake lock while it runs (`scripts/check-s24-speed.sh`). S24 SM-S9210, Android 17, 4 KiB pages, 889 MiB pool (MemTotal / 8); on battery (92 to 85%), 32–34 °C, thermal status 0, screen off and untouched for every run, `:linux` in the `/foreground` cpuset each time. Pairs v0.1.2/v0.1.3, v0.1.3/v0.1.2, v0.1.2/v0.1.3; every workload ran once untimed first, so none read its files from flash while timed, and every output was checked. The Mac columns are the same workloads with frozen runners of the two releases, the same day.

| Workload | S24 v0.1.2 | S24 v0.1.3 | S24 change | Mac change |
| --- | ---: | ---: | ---: | ---: |
| Cold `go build` (a program importing `os`, empty cache) | 51.57, 87.58, 52.77 | 46.96, 34.94, 46.96 | −11% | −13% |
| `go test` of a small package, cache primed | 3.74, 4.42, 3.07 | 4.33, 2.27, 3.00 | none measurable | −2% |
| `bc \| bc \| md5sum` at bound 4096 | 17.27, 16.01, 16.76 | 17.29, 11.83 | none measurable | −1% |
| Python loop (`s+=i*i%7`, 2 M iterations) | 5.88, 6.07, 5.98 | 2.49, 2.51 | −58% | −41% |

Seconds; the change is of the medians. The second pair ran fast in v0.1.3 and slow in v0.1.2's `go build` (87.58 s) across the board; without it the cold build moved −8.9% and −11.0% in its pairs. adb dropped during the third pair's v0.1.3 `bc`, so `bc` and Python have two v0.1.3 runs. As on the Mac, the Python loop gains most (its heap no longer misses the TLB and its indirect branches no longer leave through full exits), Go gains about a tenth, and `bc` and a warm `go test` stay where they were. Staging the 127 MB of Alpine packages over wireless adb took 8 of the session's 23 minutes. On a cold `go test` the guest pool peaked 1–3% higher in v0.1.3 (348 against 337–343 MB, Mac, two runs each), which matters only for a pool as small as an emulator's (312 MiB, where it was killed).

### Translation: what holds the translator mutex, and one cache maintenance pass (Mac, 2026-11-30)

Counted cold `go build` (Mac M4, `PL_XLAT_PROFILE` with the translator-mutex counters of branch `spike-f`): 13.9 M blocks translated; 0.8 M acquisitions found the mutex held and waited 37 thread-seconds, 41% of it for a block another thread was translating. Inside the mutex, placing a block (13.3 M placements, 9.0 thread-seconds) was 43% cache maintenance, 27% publication and link patching (each patch also maintains the cache), 17% copying and resolving edges. Emitting a block before taking the mutex (spike) therefore changed nothing (−1% / +1%, noise) and was dropped.

`xl_sync_code` cleaned and invalidated both views of each written range; one pass over the executed view does both, since data cache maintenance by any alias reaches the physically indexed lines and instruction cache invalidation must name the executed address (`766c4ec`). Quiet A/B of frozen runners under the timing lock, three rounds alternating, medians, main (`bc4f596`) against main with this commit: cold `go build` fell from 21.52 to 20.92 s (−2.8%), and `go test` fell from 25.52 to 24.25 s (−5.0%). On the spike branch (with the emitting change) the same pass cut `go build` from 21.58 to 20.41 s and cut the sampled mutex wait from 4.61 to 3.78 s. **Mac only; the S24 run (memfd dual view, Android `__clear_cache`) comes in the next slot.**

---

## Kernel and concurrency

### Correctness parity gates (Mac vs Alpine VM)

| Suite / check | Result | Notes / still-valid exclusions |
| --- | --- | --- |
| BusyBox 1.37.0 upstream suite | Exact parity: same 13 failures on guest and VM | 897 pass, 25 skip, 1 untested; Mac 3.07–3.11× VM (100–102 s vs 33 s); S24 653 s. |
| musl `libc-test` (284 executables) | Scoped 266-case gate: exact parity (12 guest, 12 native) | Deferred exclusions in Step 5 (18 cases): robust/PI futexes, SysV IPC (`ipc_*`), plus `socket` and `sem_open`/`sem_close-unmap` which have since been implemented (`a7ea6a1`, `091b588`). |
| CPython 3.14 seven-module suite | 1,183 tests, 117 skips, exact parity on Mac and emulator | Six named exclusions (`tests/step7-python-ignore.txt`): 3 PTY tests (no terminal/PTY by design) and 3 xattr tests (`EOPNOTSUPP`). On S24, `test_timerfd_ns_TFD_TIMER_ABSTIME` flakes ~1 in 10 cold runs on its 1 ms tolerance (warm median 3 µs). |
| 10-minute 8-thread stress + `PL_CHECK_POOL=1` | Pass on Mac and S24 (`:linux`) | Mac: 4.73 B checked increments, 18.5 M map/unmap rounds, 577 k fork/wait pairs; S24: 607 M increments, 2.37 M rounds, 74 k fork/wait pairs; pool audit exact (root + vvar frames left). |
| Fault-race stress + `PL_CHECK_POOL=1` | Pass on Mac (300 s + 60 s with 0.5 ms artificial fault hold) | 200.7 M checked writes, 2.16 M remaps, 336 k forks/vfork-execs; pool audit exact. |

### Lease stops, copy-out, and signals (2026-11-21)

- **Lease revocation overhead is small in real workloads.** In the Step 7 Python suite, lease drain summed to < 0.9% of wall time on Mac and 0.2% on S24 (0.55 s of 242 s). The grace-period TLB invalidation upgrade was therefore rejected.
- **Direct copy-out fast path.** Checking that output pages are present, writable, private, and free of `CODE` (and fork-shared exec) before stopping siblings cut Mac mm stops by **98–99%** (`npm test`: 925 k to 16 k, drain 5.84 to 0.03 s; `go build`: 465 k to 2.1 k, drain 9.50 to 0.06 s) and cut staged `npm test` from 16.9 to 4.7 s and `cargo test` from 4.2 to 2.2 s.
- **Direct signal-frame copy.** Applying the same check before stopping siblings on signal delivery cut Go signal stops from 11,148 to 805 (drain 1.06 to 0.065 s).

### Guest clock vDSO (2026-11-21..23)

- `clock_gettime` accounted for 48% of Mac Go kernel-lock wait before the vDSO. Exporting `__kernel_clock_gettime`, `__kernel_gettimeofday`, and `__kernel_clock_getres` via `AT_SYSINFO_EHDR` cut contended `clock_gettime` acquisitions in Go from ~700 k to ≤ 12 and sped up cold Mac `go build` by **7.0%** (34.13 to 31.76 s).
- Confirmed on S24 (`CNTFRQ_EL0` = 19.2 MHz, 52 ns step, monotonic across all reachable cores within 1.7 µs of `CLOCK_MONOTONIC` over 10 ms sleeps); advertised on both macOS and Android (`2f171d1`).

### Kernel lock and wake-ups (2026-11-23..27)

Measured and built in [kernel-lock.md](kernel-lock.md):
- **Narrow waiters** eliminated 93–94% of futile wake-ups in Go and ~100% in `bc`, cutting S24 cold `go build` **−12%** (228 to 200 s), `go test` **−13%** (267 to 232 s), and `bc` **−24%** (366 to 278 s).
- **Per-address-space lock + fast faults (option B)** handled 92% of Go page faults without the kernel lock, halving remaining S24 Go lock wait (**−47 to −51%**; share 13–17% to 7–9%).
- **Unlocked exit teardown (A1/A2)** cut Mac Go task-exit lock holds by ~80%.
- **Per-pipe lock (option C) rejected.** `bc` remains ~27–30% lock wait on two pipes; bulk pipe copy and narrow `Proc::wait` (A4) are deferred.

### Named FIFOs (2026-11-29)

D21; fixture `tests/fifo.c` (in `make check`, on TmpFs and StoreFs). It passes natively in `alpine:3.24` and failed before. All on the Mac; native is the colima VM.
- **Real programs.**
  - GNU make 4.4.1 `-j8` with its default FIFO jobserver (`--jobserver-auth=fifo:…`) builds Lua 5.4.7 in 9 s (native 1 s); before: `init jobserver pipe: Bad file descriptor`.
  - `mkfifo` pipelines (`sort`, `gzip`, `tee`) give the same output as native.
  - CPython `test_eintr` (blocking FIFO opens interrupted by signals) and `test_asyncio.test_events -k fifo` pass as native; before: 2 and 5 errors.
- **Pipe path.** Round-trip time fell from 15.25 to 15.16 µs, and throughput rose from 868 to 872 MiB/s. FIFO throughput 873 MiB/s (native 3,319). FIFO open+close pairs 516k/s (native 677k).
- We ran six alternating pairs of cold `go build cmd/gofmt` on a loaded host (load 6–17). The median pair difference was about +0.05 s, with no measurable change.
- **Gates.** BusyBox 13 and 13; libc-test 12 and 12; step 7 Python SUCCESS on both sides.

### Pipe copy, CPU time and `pidfd_open` (2026-11-29)

D22 and A4 of [kernel-lock.md](kernel-lock.md#3-rejected-and-deferred-alternatives). Fixture `tests/cpu-times.c` (in `make check`) passes natively in `alpine:3.24` and failed before; `tests/cpu-bench.c` times the calls. Mac; native is the colima VM, same session; medians of 5 alternating runs.
- Copying by slices raised pipe throughput from 877 to 3,371 MiB/s (native 2,436 that session, 3,182 the session before). FIFO throughput rose from 921 to 3,401 MiB/s. Round-trip time (8.15 to 8.24 µs) and FIFO opens (426k to 424k/s) were unchanged. In three alternating pairs, BusyBox `bc | bc | md5sum` fell from 57.7 to 56.1 s (−3%) with the same output.
- **Cost of the calls.** `getrusage(RUSAGE_SELF)` 527 ns with one thread and 3.35 µs with eight (native 192 and 260 ns); each live thread is one host clock read (`thread_info` on macOS). `times` 542 ns, `CLOCK_PROCESS_CPUTIME_ID` 519 ns. Task exit adds one clock read: fork + exit + wait 29.0 to 28.2 µs (noise).
- **Real programs before and after (native the same as after).**
  - ImageMagick 7.1.2 `-bench` printed `3553570.02u` or `-2001599.94u`, now `2.07u`.
  - The ash `times` builtin printed `51584040m58.360s`, now `0m1.290s`.
  - `/usr/bin/time` printed `user 0.00`, now `user 1.34` for a 1.35 s loop.
  - Python `resource.getrusage` raised `ENOSYS`; now it reports the child's 1.35 s, and `time.process_time` leaves out the child.
  - asyncio picks the pidfd child watcher.
  - CPython suites now match native: `test_resource` (failed before), `test_time` (3 errors before: `clock_settime`, `pthread_getcpuclockid`), `test_asyncio.test_subprocess` (41 skipped before, none now), and the `pidfd`, `times` and `wait` tests of `test_posix`, `test_os` and `test_subprocess`.
  - `cargo test` passes, as before; its `getrusage` calls no longer print `ENOSYS`.
- Three alternating pairs of cold `go build cmd/gofmt` on a loaded host (load 11–17) showed no regression. After minus before was −2.1, −0.3, and −0.7 s.
- **Gates.** BusyBox 13 and 13; libc-test 12 and 12; step 7 Python SUCCESS on both sides.

---

## Memory and caches

### Peak guest pool and code memory

The default pool size is `clamp(MemTotal / 8, 256 MiB, 1 GiB)`. This gives **889 MiB** on S24 and **312 MiB** on the 16 KiB emulator.

| Workload | Guest pool peak | Largest PID code | Notes / limits |
| --- | ---: | ---: | --- |
| Offline `apk add python3 git curl` | 49.2 MiB | 3.5 MiB | Same across Mac, emulator, S24. |
| CPython 7-module suite | 61.7–71.4 MiB | 24.2 MiB | Kept the 256 MiB floor and 1/8 rule. |
| `npm install` (3 packages) | 65–73 MiB | 32.0 MiB (fills cap) | 8–9 full-arena flushes at 32 MiB cap. |
| `cargo build` / `cargo test` / cold crate | 120 / 132 / 134 MiB | ~47 MiB (instance) | Fits both 312 MiB and 889 MiB caps. |
| Cold `go build` / `go test` | **331–349 / 345–395 MiB** | — | **Fails OOM at 312 MiB** (2.4 GiB device); fits 889 MiB (S24) with 18.5–20.2 k mapped TmpFs pages (~72–79 MiB). |
| Astro 7 / Svelte 5 / Tailwind 4 / sharp site build (42 pages, 40 images) | **1,095 MiB** (Mac) | — | **Fails OOM at 889 MiB and 1 GiB** (native peak 1.37 GB RSS); succeeded on S24 with a 1.5 GiB override. |

### Shared file mappings and caches

- **Live file pages ([page-cache.md](page-cache.md)).** Read-only `MAP_SHARED` on StoreFs unblocked Node/ICU (`icudt78l.dat`); read-only and writable `MAP_SHARED` plus mode-0 `fallocate` on TmpFs unblocked the Go compiler and linker (`/tmp/go-build/...`).
- **Image-keyed arena reuse limit.** `python3 -c pass` translates 37 k slots (6.05 MiB) across 325 executable pages, but 280 of those pages belong to DSOs mapped later by `ld-musl` (`0x6fffbe9000+`), so whole-image reuse at `execve` misses. Per-file cross-process reuse was measured at an 8.6% translation-only ceiling for cold Go build (12.2% for Cargo, 0% for one-shot CLIs) and was **not built** because S24 Python startup (212–250 ms) beat the 1 s budget by 4× without it.
- **Host memory return limit.** `FramePool` recycles frames internally (`BinaryHeap` lowest-first) but does not call `madvise(MADV_DONTNEED)`; host RSS is returned to the OS on `pl_close` (or `:linux` process exit).
- **128 MiB ELF loader limit.** `FileSource::read_all` caps whole-file ELF reads at 128 MiB (`EOVERFLOW` on 265 MiB Chromium; see [boundary.md](boundary.md)).

---

## Files and storage

- **Bootstrap parity.** Writing BusyBox, `ld-musl`, and the pinned Alpine 3.24.4 minirootfs via `pl_file_write` and unpacking with guest `busybox tar` produced the exact 515-entry VM tree hash on Mac, 16 KiB emulator, and S24 (0.50–0.79 s on S24).
- **Crash consistency (`ext4 data=ordered`).** The store passed 1,000/1,000 host `SIGKILL` + `pilinux fsck` trials on Mac for both offline `apk` fixture and Step 7 `apk add python3 git curl`, plus 300/300 each for orphan reclamation, shared-mapping orphans, and sealed-journal recovery, plus real `:linux` worker kills on emulator and S24. These trials tested recovery from process kills, not power loss.
- **Orphan reclamation (ext4 model).** Without live reclamation, 100 install/uninstall cycles of Python+Git+curl grew the store from 63.6 MiB to **6.32 GiB** (140,523 objects). With durable orphan records and inode pinning, 100 cycles stayed flat on emulator and S24 (**122 objects, 36.6 MiB payload, 37–39 MiB allocated**, retained pool flat at 2.82 MiB).
- **Clean reopen and sealed journal (`meta/clean`).** Skipping the full object scan on clean reopen and sealing short journals at close instead of rewriting the full snapshot cut Mac `go version` open/close from **163 / 225 ms** to **21.5 / 1.3 ms** (read-only) or **15.6 ms** (after a 1-byte write), and removed a 765 ms background flush that previously slowed the second `python3` start on the emulator from 551 ms to 1,053 ms.

### Parallel file reads: store reads without the kernel lock (Mac, 2026-11-29)

ripgrep over the Linux v6.12 tree (86,680 files) in a store, the boundary probe that was 49× native ([boundary.md](boundary.md#concurrency-and-duration-run-mac-host)). Wall profile with hold times ([kernel-lock.md](kernel-lock.md)) of main at `d6377e2`: with one thread, 59% of the sampled wall was store I/O inside `read` (2.66 of 4.52 s), done under the kernel lock: each read opened the object file, read it and closed it. With eight threads the threads took turns: the lock was held 4.03 of 5.31 s, 3.33 s of it by `read`, and the threads waited 35 thread-seconds for it; translated code was 0.11 s.

Two commits: the store keeps read handles of the last 64 objects it read (`4403dab`); a `read`/`pread64` of a store file plans under the lock, opens and reads the object without it, and the syscall uses the bytes only if the open file still names that inode at that offset (`3460229`, [design.md](design.md) store rules unchanged: reads change nothing on disk). Quiet A/B of frozen runners, five rounds alternating, the tree read once just before each run so the host page cache holds it; no other worker running, 1-minute load at most 4.3. Seconds, medians; native is the same Alpine binaries in the Linux VM, same session.

| Workload | Before | After | Change | Native | After / native |
| --- | ---: | ---: | ---: | ---: | ---: |
| `rg -c 'static inline' -j1` | 4.63 | 3.56 | −23% | 0.65 | 5.5× |
| `rg … -j2` | 5.14 | 2.51 | −51% | 0.42 | 6.0× |
| `rg … -j4` | 5.47 | 2.54 | −54% | 0.24 | 10.6× |
| `rg … -j8` | 5.51 | 3.00 | −46% | 0.25 | 12× |
| Python walk reading every file (`os.walk`, `read()`) | 4.81 | 4.70 | −2% | 1.19 | 3.9× |
| `fd -e c` (three rounds) | 0.56 | 0.53 | — | 0.09 | 5.9× |
| `git status` of the tree (three rounds) | 0.64 | 0.63 | — | 0.14 | 4.5× |
| cold `go build` / `go test` of Step 8 (three rounds) | 21.68 / 24.74 | 21.59 / 24.61 | −0.4% / −0.5% | | |

A few runs took 6–12 s because the host page cache had dropped part of the tree. Those runs were in the before column for `rg -j4`, `rg -j8`, and the Python walk. The table reports medians. An earlier session that overlapped another worker's gates is not used. The handle cache alone gave −21 to −23% at every thread count; reads without the lock gave nothing until the object's open also moved out of the lock (the first read of each file held the lock 8–33 µs for that open), then −33 to −42% more with two or more threads.

**What is left.** With eight threads the lock is still held 1.40 of 2.87 s of a profiled run, by about one million acquisitions (`openat`, `close`, `fcntl`, `readlinkat` and the two short holds of each `read`), and the threads wait 17 thread-seconds for it: past two threads the cost is handing the one lock around, not holding it. One thread still spends most of its time opening and reading object files on the host. The Python walk and `git status` are bound by the per-syscall cost and `stat`, which this does not touch.

---

## Network and crypto

- **Crypto budget (3× native).** Alpine `libcrypto.so.3` EVP benchmark (2 GiB SHA-256, 4 GiB AES-128-GCM, matching digests/tags):
  - **Mac vs VM.** SHA-256 **1.00×**, AES-128-GCM **1.20×**.
  - **S24 vs native S24.** SHA-256 **1.10×** (app) / **0.93×** (`:linux`); AES-128-GCM **1.28×** (app) / **1.79×** (`:linux`). Both were below 3×.
- **Platform quirks found by real workloads.**
  - **Darwin `TCP_CORK`.** Mapping Linux `TCP_CORK` to macOS `TCP_NOPUSH` stalled reused HTTP connections by ~5 s per request (`apk add` took 5 s/package). On Darwin `TCP_CORK` is now remembered in the kernel without touching the host socket (`4a974fe`); Android passes `TCP_CORK` through.
  - **`epoll` on INET sockets.** Go module downloads timed out on TLS because `epoll_pwait` omitted the bounded host-fd recheck for `Fd::Inet`. Fixing it brought cold `go mod download` from timeout to 1.00 s (Mac) vs 0.20 s (VM).
  - **Android app network sandbox (S24 & emulator).** Direct UDP/53 to active-link DNS servers (including a VPN resolver over IPv4 and IPv6) and standard TCP options (`SO_ERROR`, `TCP_NODELAY`, `TCP_CORK`, keepalive) are allowed. `NETLINK_ROUTE` `bind` returns `EACCES` (expected on Android); no tested workload required netlink. Untested on S24: AAAA-only / TCP DNS truncation retry, mobile data, Private DNS on, and mid-command network switches.
- **Static/musl vs glibc.** Alpine packages (`nodejs`, `go`, `rust`/`cargo`, `python3`, `git`, `curl`, `py3-django`) and static/musl releases (`gh`, `rg`, `uv`, `jq`) match VM outputs. Upstream glibc binaries fail identically on Alpine VM and pi-linux (`gcompat` lacks `__res_init` / `fcntl64`); v1 stays musl/Alpine-only.

---

## Android hosting and S24

### Process hosting comparison (S24 Step 3 test app, 2026-11-20)

| Metric (S24, n=5 medians) | In-process (main) | Separate `:linux` service |
| --- | ---: | ---: |
| Cold / warm `busybox true` | 52.6 / 7.5 ms | 119.9 / 18.2 ms |
| 64 MiB stdout pipe throughput | 512 MB/s | 256 MB/s |
| Extra PSS (idle / touching 200 MiB) | baseline | +14.2 / +16.4 MiB |
| Guarded wild store or Rust panic | Main survives, instance fails | Both survive, instance fails |
| Unguarded wild store | **Main dies** | **`:linux` dies, main survives** (recovers in 122 ms) |
| Bundled rootfs assets in APK | +4.96 MB (+35% on host app); import + open 270 ms | same |

This established the `:linux` service process, APK-bundled rootfs, and `clamp(MemTotal / 8, 256 MiB, 1 GiB)` decisions.

### S24 production findings that revised hosting assumptions (2026-11-23..27)

1. **Idle `:linux` dies in seconds, not minutes.** With normal user apps open (`MemAvailable` ~1.5 GiB), Android's LMK killed cached `:linux` and main processes within seconds after a foreground hold ended. The 2026-11-20 assumption of a 5-minute idle lifetime does not hold; `:linux` must stay a foreground service while any command or guest process runs, and apps must expect a cold reopen between idle periods (for JNI open timings see [embedding.md](embedding.md#s24-results-2026-11-28-run)).
2. **Partial wake lock is mandatory.** Without a wake lock in `:linux`, the S24 suspended for 112 s inside a 450 s screen-off `bc` run on battery (and 9.8–51.6 s in Step 3 rechecks). Adding the partial wake lock (`628242f`) eliminated sleep across full runs.
3. **Foreground-service scheduling (`:linux` runs on small cores).** Measured on S24:
   - Eight-thread stress: `:linux` achieved 0.89–1.01 M inc/s (both behind a visible activity and as a foreground service) vs 3.5 M inc/s in the visible app process (~¼ rate).
   - Cold `go build` (alternating A/B, 2026-11-27): **165.1 s** median in `:linux` foreground service vs **105.1 s** in the visible app process (1.6× slower). `:linux` threads ran 59% of samples on small cores 0–1 (2.27 GHz) and spent a third of samples in Samsung's `moderate` cpuset, while the visible app ran in `top-app` on big/prime cores 2–7. Whether a background app foreground service (no visible activity) differs from `:linux` was not measured.
4. **Screen-off long-run survival.** Four starts totaled 74 minutes (longest single run 33.1 minutes, charger connected, main killed at minute 2): `:linux` held `oom_score_adj = 200` throughout, kept heartbeats within 2 s, and sustained 93% of one core. A full 60-minute battery-only screen-off run was not completed.

### Performance directions on the S24: native baseline and spikes (2026-11-30)

The user wants native S24 performance without a computer or sending guest data off the phone. These experiments measure that gap and test two ways to reduce it. S24 SM-S9210, Android 17, 4 KiB pages, on battery, thermal status 0; native is the same Alpine and official Go binaries started from `adb shell` (through `ld-musl --library-path`, since stock Android has no `/lib/ld-musl-aarch64.so.1`), pi-linux the test app's `:linux` service; three runs, medians.

| Workload | Native | v0.1.3 | Gap |
| --- | ---: | ---: | ---: |
| Cold `go build` of a small program | 3.53 s | 33.6 s | 9.5× |
| `go test`, cache primed | 0.53 s | 4.58 s | 8.7× |
| `bc \| bc \| md5sum` (bound 4096) | 1.65 s | 15.0 s | 9.1× |
| Python loop (2 M iterations) | 0.34 s | 2.48 s | 7.3× |
| `python3 -c pass` | 48 ms | 162 ms | 3.4× |
| `rg -j1` / `-j8`, Go source tree | 0.35 / 0.27 s | 4.32 / 10.8 s (main with lock-free reads: 1.66 / 6.29 s) | 12× / 40× |
| `git status` / `log` / `diff` (small repository) | 16–21 ms | 40–93 ms | 2–5× |

Native `pip install` cannot run on stock Android (pip starts children through `/lib/ld-musl-aarch64.so.1`); pi-linux can.

- **E, scheduling.** With the app open on the home screen, the same commands in the visible main process (top-app) against `:linux`, two sessions: cold `go build` −41 and −47%, Python −32 and −41%, `bc` −34 and −28%. Thread samples (field 39 of each `stat`, 1 Hz): `:linux` about half on the small cores 0–1, the main process 14%. An ADPF hint session over every `:linux` thread changed neither (D24).
- **B, native execution inside an app (targetSdk 36).** An executable in the APK's library directory may run, a file in the app's data may not (`execute_no_trans`), but may be mapped executable. A loader that maps a guest ELF from a memfd ran Alpine's Python at native speed: the Python loop 341 ms against 338 ms native (2.48 s under pi-linux v0.1.3); `rg`, git and static Go run too. A trapped syscall costs 1.1 µs in the guest process, a round trip to another process 24–41 µs. Two limits from Android: the phantom process killer trimmed 41 processes of one app to 32 within about 25 s, and the app seccomp filter traps set-id calls, which musl makes with all signals blocked, so Alpine's BusyBox is killed at its `setgid`. Those limits led to the hybrid design in D23.

### S24 workload timings (`:linux` foreground service, 889 MiB pool)

| Workload | S24 time | Reference / notes |
| --- | ---: | --- |
| `python3 -c pass` (cold / 2nd start) | **212–250 / 193–228 ms** | **Met 1 s budget** (Mac 65 ms; emulator 586 ms). |
| `jq` / `rg` / `uv` / `gh` | 0.06 / 0.07 / 0.18 / 0.81 s | Native S24: 0.01 / <0.01 / 0.01–0.02 / 0.07–0.12 s. |
| `node -e` / V8 opt-deopt | 0.80 / 1.19 s | Mac guest: 0.24 / 0.51 s. |
| `npm test` (staged) / `npm install` | 10.7 / 15.8 s | Mac guest: 4.7 / 2.96 s (`npm install` on S24 included slow network). |
| `cargo build` / `cargo test` | 6.9 / 8.8 s | Mac guest: 1.6–2.2 / 2.2 s. |
| `go build` cold (after narrow waiters + lock B) | **150.5 s** (median; 165 s in U3) | Down from 228 s baseline; 105 s in visible app process; Mac 28 s. |
| `go test` cold (after narrow waiters + lock B) | **191.9 s** (median) | Down from 267 s baseline; Mac 32 s. |
| `bc \| bc \| md5sum` (reduced / full) | 9.4 s (5.1×) / 278 s (after wakeups) | 10.1× native before wakeups; disproved emulator's 84× ratio. |
| `1,000 × busybox true` | 5.07 s (0.85× native) | Same-session native S24 fork cost 6 ms/exec; guest absolute cost 5 ms/exec. |
| Django 5.2.19 install + startproject + runserver | 12 s / 2.1 s / 3.5 s (0.12–0.17 s/req) | `manage.py migrate` previously hit `rev16` `SIGILL` (fixed in complete SIMD sweep) and `pwritev2` `ENOSYS`. |
| Astro 7 / sharp / pagefind site build (1.5 GiB pool) | 324.7 s (`pnpm install` 160 s) | All 91 images and all JS/CSS byte-identical to VM; 4 HTML posts differed in first-theme syntax highlighting (likely slow-run highlighter timeout, unconfirmed). |
