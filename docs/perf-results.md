# Mac performance: npm, Go, Cargo and short commands

## Follow-up: wake only the tasks an event is for

**The `bc` pipeline went from 4.32 to 3.01 s on the Mac (reduced bound; 71 to 53 s at the full bound) and a cold `go build` from 32.0 to 29.2 s; the BusyBox suite ran in 100 s at the gates (3.07× the VM; 139 s at the previous gates, not a controlled pair).** Every event used to wake every parked task, which then took the kernel lock to find the event was not for it: 601,540 such wake-ups in the `bc` pipeline and 1,378,441 in the Go build, now 41 and 89,233. The lock is not split. Design, measurements and gates: [kernel-wakeups.md](kernel-wakeups.md). The S24, where the lock wait was 23–30% of these workloads, has not run it yet.

## Follow-up: code invalidation by guest page

**`npm install` went from 8.07 s to 2.96 s on the Mac (22× → 8.3× the VM); `node -e` from 0.31 s to 0.24 s.** A write to a page of JIT code now retires the blocks of that page and leaves the rest of the arena published ([design and what was built](code-invalidation.md)). The store into its own code page that never completed is fixed. Both commands print what the VM prints.

Quiet timing: five alternating pairs per arm, the frozen runner from before the change (`e41fdf6`) against the final one, each Mac run paired with a VM run of the same command, no profiler, no Android emulator. **Not isolated:** the unrelated `elegant_meitner` container was using 66–80% of one CPU in the VM before and after the series; it was left alone. Mac time includes open and close.

| | Before, median [range] (s) | After, median [range] (s) | VM median (s) | Mac ÷ VM, before → after |
| --- | ---: | ---: | ---: | ---: |
| `npm install`, whole run | 8.072 [7.859–8.173] | 2.960 [2.902–2.963] | 0.363 / 0.355 | 22.2× → 8.3× |
| `npm install`, command phase | 8.024 | 2.893 | | |
| `node -e`, whole run | 0.313 [0.279–0.361] | 0.238 [0.214–0.265] | 0.031 / 0.024 | 10.3× → 10.1× |
| `node -e`, command phase | 0.246 | 0.211 | | |

- The two VM medians are the pairs of each arm. At 25–30 ms the VM's own spread (0.023–0.045 s) is as large as the difference, so the `node -e` ratio says little; its command phase lost 35 ms.
- The open phase of `node -e` varied between 14 and 151 ms in both arms in a separate check. The change does not touch it.

One profiled run and one counted run per column, the same day and store clone. "Before" is the commit that only adds the cause of each flush (`7828883`); it flushes exactly as `e41fdf6` does for these two commands.

| | `npm install` before | `npm install` after | `node -e` before | `node -e` after |
| --- | ---: | ---: | ---: | ---: |
| Sampled wall (s) | 9.188 | 3.069 | 0.328 | 0.208 |
| Translation (s) | 4.851 | 0.890 | 0.135 | 0.101 |
| Translator mutex (s) | 1.971 | 0.302 | 0.010 | 0.004 |
| Generated code + entry/exit (s) | 1.665 | 1.368 | 0.078 | 0.074 |
| Lease drain, sampled (s) | 0.013 | 0.014 | 0.001 | — |
| Whole-arena flushes | 226 | 9 | 2 | 0 |
| … caused by a write to CODE | 226 | 0 | 2 | 0 |
| … by a full arena | 0 | 9 | 0 | 0 |
| … by the bound on retired code | n/a | 0 | n/a | 0 |
| … shared after fork, or unmap/remap/protect | 0 | 0 | 0 | 0 |
| Invalidations by page | n/a | 253 | n/a | 3 |
| Pages / blocks / bytes retired | n/a | 253 / 5,971 / 2,306,696 | n/a | 5 / 219 / 91,416 |
| Published blocks | 5,130,543 | 870,365 | 105,377 | 77,456 |
| Same-process byte-identical file repeats | 4,564,653 (89.0%) | 565,766 (65.0%) | 27,835 (26.4%) | 0 |
| Block-table misses / lookups | 5.14M / 6.06M | 0.88M / 2.00M | 107k / 179k | 80k / 199k |
| Direct fallback exits | 4.02M | 0.65M | 74.9k | 52.6k |
| Indirect misses / full exits | 8.79M / 1.97M | 8.78M / 1.28M | 332k / 89.8k | 331k / 132k |
| Peak code, largest process (MiB) | 21.6 | 32.0 | 18.6 | 21.9 |
| Peak arena metadata, same process (MiB) | 13.1 | 20.1 | 10.4 | 15.6 |

- All invalidations in `npm install` came from write faults on CODE pages. In `node -e` two calls came from write faults (2 pages, 140 blocks) and one from `madvise` (3 pages, 79 blocks). `munmap` never named a page that held code in either run.
- The largest process is `/usr/bin/node` in both. In `npm install` it now fills its 32 MiB reservation, as decision U3 expected. Metadata is block records (112 bytes each, 96 before), table generations, links and the page map. It is host memory outside the guest pool.
- `node -e` takes more full indirect exits than before (132k against 90k) with the same number of misses. The assembly probe looks at one table slot, and a table that is never emptied is fuller. That is about 4 ms at 100 ns each (estimate); not changed.
- Stops did not move: 9,115 against 9,092 in `npm install`. The gain is all in translation and in waiting for the translator.

**The second half of the gate is not met.** The design asked for same-process file repeats below 10% of published blocks in `npm install`. They fell from 4.56M to 0.57M, but so did everything else, and they are still 65% of what is published. Every one of them follows a flush of a full arena: the run translates 234,801 distinct file offsets (about 69 MB of host code) and its JIT code into a 32 MiB arena, and each of the nine times the arena fills, the code still in use is emitted again. The design expected three or four such flushes and a few percent.

A check that is **not in the repository**: the same build with the reservation raised from 32 to 128 MiB (two constants).

| `npm install` | 32 MiB (built) | 128 MiB (experiment) |
| --- | ---: | ---: |
| Whole-arena flushes | 9 | 0 |
| Published blocks / same-process file repeats | 870,365 / 565,766 (65.0%) | 270,748 / 888 (0.3%) |
| Sampled translation (s) | 0.890 | 0.287 |
| Command phase, three alternating Mac runs (s) | 2.862–2.923 | 2.174–2.232 |
| Peak code / metadata, `node` process (MiB) | 32.0 / 20.1 | 78.5 / 47.6 |

So the remaining repeats are the price of the 32 MiB limit: about 0.7 s of this run against about 74 MiB more host memory in one process. Decision U3 left the limit as it is until the S24 is measured; this is the number for that decision. 128 MiB is also the reach of a direct branch, so it is the largest arena the translator can have without other changes.

Nothing reached the bound on retired code (`max(live, 1 MiB)`): hole reuse stays unbuilt (decision U2).

**Parity.** `node -e`, the V8 optimize/deoptimize script, `npm install` and `npm test` exit 0 on both sides with the same output after durations are masked. After `npm install` the 17 installed files hash the same, there are no symbolic links on either side, and `package-lock.json` is identical. With `--trace-opt --trace-deopt` both sides compile `sum` with TurboFan twice with one eager `wrong map` deopt between; the concurrent Maglev job finishes on the VM and is aborted for the higher tier on the Mac, before this change as well. One pair each of `cargo build`, and of `go build` and `go test` at 889 MiB, also exited 0 on both sides with the same output.

**Builds that fork a lot did not change.** Mac only, alternating runners, whole run in seconds:

| | Before | After |
| --- | --- | --- |
| `cargo build` + run, three runs | 2.233, 2.224, 2.170 | 2.336, 2.200, 1.546 |
| cold `go build` + run at 889 MiB, two runs | 35.217, 34.929 | 34.724, 34.694 |

**Regression gates on the final build,** each as its own results page describes it:

| Gate | Result |
| --- | --- |
| BusyBox test suite against the VM ([step 4](step4-results.md)) | The same 13 unique failures on both sides. Guest 138.79 s, native 32.65 s (4.25×; one run, not a quiet ratio). |
| Scoped libc-test ([step 5](step5-results.md#libc-test-comparison)) | 266 cases, 12 failures natively and 12 on pi-linux, the same ones. |
| Ten-minute eight-thread stress with the pool audit | Exit 0 after 600 s: 4,379,019,008 checked increments, 17,105,543 map/unmap rounds, 534,553 fork/wait pairs; only the instance root frame remained. |

**Tests.** `make check` passes at every commit: 66 Rust tests, the translator tests of [`tests/xlat-inval.c`](../tests/xlat-inval.c) plain and under ThreadSanitizer, the step 5 patch stress and publication pauses unchanged, and [`tests/code-pages.c`](../tests/code-pages.c), which also passes on the Alpine VM. Nothing ran on Android: the cross-build is part of `make check`, the S24 was offline.

Evidence: `build/perf/code-invalidation/` (`quiet1/`, `c0-*` and `c4-*` profiles, counts and summaries, `a128-*` for the experiment, `c4-parity/`, `v8-trace.*`, `builds-quiet/`, `gates.log` with `busybox.log`, `libc.log` and `stress-600.log`). `scripts/step7-memory.py` prints the flush causes, the invalidation totals and the per-process peaks from a `PL_MEMORY_PROFILE` trace.

## Follow-up: clock reads from the guest vDSO

The Mac loader supplies `AT_SYSINFO_EHDR` on spawn and exec. The relocation-free arm64 `linux-vdso.so.1` exports `__kernel_clock_gettime`, `__kernel_gettimeofday` and `__kernel_clock_getres` at `LINUX_2.6.39`; the existing signal trampoline is unchanged. [Linux docs and gVisor references](references.md#guest-clock-vdso).

The guest reads `CNTVCT_EL0` and an instance-wide read-only data page (shared across fork). The timer publishes calibrated time bases with a sequence count every 10 ms while guest tasks are active. An odd or changed sequence or an expired sample goes through the syscall instead of spinning. Realtime, monotonic and boottime interpolate from the counter; the coarse clocks return the last sampled coarse value. Linux has no separate boottime-coarse ID. Darwin supplies realtime, awake uptime for monotonic and continuous time for boottime; coarse time there is quantized to 10 ms. CPU clocks and unrecognized IDs take the syscall path. This measures awake execution; system sleep and adjustments to host time were not exercised.

Apple M4 native `CNTFRQ_EL0` was 1 GHz and its tick deltas agreed with the Darwin monotonic clock in three 10 ms sleeps. The standalone counter ELF passed on native AArch64 Alpine and under pi-linux on Mac. The decoder already passes both MRS instructions through, so it did not change. Android cross-build passed, but the device was offline; the loader does **not** advertise the vDSO on Android until the counter can be tested there. (Since then the S24 passed the counter probe and the loader advertises the vDSO on Android: [s24-results.md](s24-results.md#1-instruction-oracle-counter-and-vdso).)

The freestanding fixture discovers and calls the versioned exports from the initial auxv, checks clocks against the corresponding syscalls, checks the fallback and rejects writable vvar. It failed at discovery with `PL_DISABLE_VDSO=1` and passed 15 consecutive enabled runs. A dynamically linked Alpine musl fixture produced **1,024** `clock_gettime` syscall trace lines with the vDSO disabled and **zero** with it enabled. Native Alpine passed the same musl fixture. `make check` passed, including 61 Rust tests and the Android cross-build.

Two alternating Mac **profiled** pairs. Same frozen library on both arms, with `PL_DISABLE_VDSO=1` as the control. The cold Go build at 889 MiB linked and ran on every arm, with matching stdout. `TestLoopback` and `TestAsyncPreemption` also passed on both arms in each pair.

| Measure | Disabled (two runs) | Enabled (two runs) |
| --- | ---: | ---: |
| Sampled wall (s) | 38.306 / 38.237 | 35.076 / 34.540 |
| All kernel-lock acquisition, sampled (s) | 6.972 / 6.931 | 4.555 / 3.972 |
| `clock_gettime` acquisition, sampled (s) | 3.252 / 3.030 | no samples / no samples |
| Contended `clock_gettime` acquisitions | 694,474 / 703,925 | 12 / 1 |
| `clock_gettime` wait summed over tasks (s) | 27.438 / 24.741 | .001639 / .000142 |

Numbers count **contended acquisitions**, not all `clock_gettime` calls. The guest clocks still have a syscall fallback. The unrelated `elegant_meitner` job was active during these profiles and was left alone. Raw evidence: `build/perf/vdso/final-profile/`, `final-musl-*.trace`, `counter.log` and `final-check.log`.

**Quiet rerun after the unrelated VM job exited:** three serial, alternating A/B pairs on the same frozen `62dfd09` build (before page-granular code invalidation), no profiling or emulator. Each arm clears the build cache and output beforehand; all six Mac and three native Alpine runs exited zero and printed `hello step8`. Mac times include instance open and close; native times include `chroot` but not Docker RPC.

| Cold `go build` + run, 889 MiB Mac pool | Median [range] (s) | Mac ÷ VM |
| --- | ---: | ---: |
| Native AArch64 Alpine | 3.849 [3.758–3.945] | — |
| Mac, vDSO disabled | 34.132 [33.929–37.402] | 8.87× |
| Mac, vDSO enabled | **31.757 [31.565–31.831]** | **8.25×** |

The Mac median improved **2.38 s (7.0%)**, and the enabled arm was faster in every pair. Ordinary background host work was not disabled. Evidence: `build/perf/vdso/quiet/` (including container CPU and adb checks).

## Follow-up: bounded work on StoreFs close

Cross-process reuse is deferred (the translation-only Go ceiling was 8.6%; npm had no qualifying reuse). Page-granular invalidation is a separate design. Neither is implemented in this follow-up.

The old 426 ms `jq` and 48 ms `go version` close samples were taken before the resolver no-op landed. At `5aea735`, a clean read-only close already returns without touching the snapshot or journal. A one-byte overwrite still triggered `StoreFs::snapshot`: sync the dirty object and directories, sync the journal, serialize the whole metadata table to `snapshot.new`, sync and rename it, sync the directory, truncate and sync the journal, then publish a clean marker. The delta profile rewrote snapshots of about 76 KB (`jq` root) and 1.47 MB (`go` root) for one inode change.

Close now keeps the existing snapshot with a small durable journal. It syncs data before metadata, then atomically seals the fully replayed journal's sequence and length. Empty markers remain compatible with empty journals. A missing, stale or torn marker still takes the recovery scan; the first object mutation still durably removes the marker *before* writing. The existing 8 MiB compaction threshold, explicit `fsck` audit and inode/orphan rules remain. Replayed orphan records can be reaped again until compaction. This moves full-table cost out of a small close, not out of open: open still reads and validates the snapshot plus the bounded journal.

Median close from five alternating frozen **profiled** pairs (ms, identical output):

| Check | Read-only, old → new | One-byte overwrite then command, old → new |
| --- | ---: | ---: |
| `jq` | 0.466 → 0.568 | 45.066 → 19.038 |
| `go version` | 1.352 → 1.295 | 38.688 → 27.872 |

After five writes the new snapshots were unchanged, with 1,210 journal bytes and a 16-byte seal in each root. The focused regression proves both that ordinary reopen skips scanning a sealed journal and that an interrupted object extension with no new record is repaired. A second regression covers an unsealed metadata-only suffix. The offline APK and shared-mapping/orphan kill gates each passed **300/300 SIGKILL + fsck** trials, plus their uninterrupted controls, starting with a nonempty sealed journal. The harness targets bytes appended after the saved baseline, not bytes already durable in it. This is process-kill testing, not power-loss testing. Evidence: `build/perf/followup-close/`.

## Follow-up: signals only stop siblings for an unsafe frame write

Posting a thread-directed signal already kicked only that task. The redundant stop was on delivery, before the kernel knew whether it needed to copy a frame. Writing a signal frame **can** fault in a page, break COW, or invalidate code, so removing the stop unconditionally is not safe. Default actions do not copy a frame. A handler path checks the entire stack/altstack frame with the existing direct-copy rule: present, writable, private, no CODE or relevant fork-shared executable mapping. An unsafe span retries with the original stop; the pending signal, wait mask and saved PC have not been changed. Group exit and explicit group wake semantics are unchanged.

In paired frozen Go build profiles at 889 MiB, signal stops went **11,148 → 805**, with a runner **8,473 → 625**, and summed signal drain **1.057 → 0.065 s**. Sampled drain across all causes went **.230 → .043 s**. Build stdout matched. `TestLoopback` and `TestAsyncPreemption` passed on both Mac variants and the Alpine VM. The altstack regression confirms an absent page leaves the signal and syscall PC intact for retry, and a prefaulted frame returns no TLB or code change. This is not a quiet speed comparison. Evidence: `build/perf/followup-signal/`.

## Follow-up experiment: shallow indirect miss

On a tag miss, the assembly stub tries the first hash slot of the current block table before saving guest registers. It uses only translator scratch registers, acquire-loads the table, slot and published code position, checks the full guest PC and uses the existing dispatcher for collisions, empty slots or unpublished placeholders. A hit repopulates the task's existing indirect cache. It never translates or locks. The original experiment performed an `ISB` on every hit; a second variant reuses the existing publication epoch rule and still synchronizes when the epoch is new or in progress. The publication fixture drives the indirect stub before and after publishing the target while growing the table, with the translator lock held.

The first variant reduced Go full indirect exits from **303.72M to 89.01M** (70.7% avoided). Raw tag misses stayed at about 303.6–303.7M out of 2.92B probes. Dispatcher C went **1.52 → 0.48 s**, but sampled whole wall was **38.72 → 38.76 s**: the assembly probe itself is in the generated-code bucket, and kernel-lock wait increased in that pair. Avoided dispatch is not a speedup on its own.

The retained epoch variant used **0.42 s** of dispatcher C and **37.42 s** sampled wall, versus **1.54 s** and **39.06 s** for the frozen pre-probe runner measured in reverse order. The counted comparison above was on the first variant; both versions share the same eligibility check. Both completed the cold 889 MiB Go build and printed the same result. The T1 test fails before the optimization on the expected extra dispatcher lookups, then passes with the register-preserving path. The concurrent test distinguishes a placeholder from published code even while the writer is paused. These single profiled pairs motivate retaining the epoch path but do not establish a quiet speedup. Evidence: `build/perf/followup-indirect/`.

## Follow-up: Go's kernel-lock callers

Two cold 889 MiB profiles on the retained indirect path: kernel-lock acquisition accounted for **6.03–6.25 s** of **36.66–36.85 s** sampled wall. Caller means the task trying to acquire the lock, **not** the task holding it. The profile marks explicit acquisitions; condition-variable sleep/reacquisition remains in its existing park or drain bucket. Summed task wait overlaps and is not wall time.

| Caller | Sampled wall (s) | Contended acquisitions | Summed task wait (s) |
| --- | ---: | ---: | ---: |
| `clock_gettime` | 2.886–2.970 | 694–705k | 23.76–24.60 |
| Write fault | 1.474–1.511 | 189k | 10.21–10.77 |
| Execute fault | .456–.481 | 44.7–45.1k | 3.37–3.44 |
| Read fault | .304–.363 | 56.1–57.6k | 2.26–2.54 |
| `fcntl` | .106–.116 | 11.3–11.4k | .58 |
| `nanosleep` | .099–.103 | 14.3–14.7k | .76–.80 |
| Poll/safe-point exit | .094–.096 | 8.1–8.3k | .70–.74 |
| All explicit acquisitions | 6.031–6.247 | — | 45.34–47.37 |

**Do not split the lock on this evidence.** Nearly 48% of sampled acquisition wait is for `clock_gettime`; all three fault kinds account for another 37%. That does not identify long lock holders or prove that fault handling can be separated from frame allocation and leases. `clock_gettime` service itself sampled only .133–.135 s. First identify clock IDs and measure how many could avoid a kernel entry with a guest vDSO while retaining a syscall fallback. Treat the ~2.9 s waiter bucket as an opportunity, not a speedup estimate. No lock split or clock fast path implemented. Evidence: `build/perf/followup-lock/profile/` (`lock_caller_*` rows).

## Quiet rerun of the close, signal and indirect-exit changes

Three retained serial pairs on the frozen **pre-vDSO** runners, after `elegant_meitner` exited. The initial round was excluded because `spindump` was busy at the host checkpoint; rounds 2–4 are below. Profilers were off, no emulator was detected, and the outputs matched (ignoring npm's reported duration). These are not a same-session comparison with the later vDSO or page-invalidation arms.

- One-byte overwrite before the CLI: median `jq` close **23.33 → 14.52 ms**; median `go version` close **34.30 → 15.63 ms**. This isolates the close change; the ordinary read-only CLI times below do not include the overwrite.
- Cold `go build` + run at 889 MiB, Mac medians [ranges]: after the close change **35.826 [35.422–35.937] s**, then with the signal change **35.286 [35.210–35.618] s**, then with the shallow indirect probe **33.980 [33.729–34.141] s**. The first two ranges overlap; the signal profile's reduction in stops is stronger evidence than this small wall delta.

| Final pre-vDSO runner | Native AArch64 Alpine median (s) | Mac median (s) | Mac ÷ VM |
| --- | ---: | ---: | ---: |
| `npm install` | .4522 | 7.8938 | 17.46× |
| Cold `go build` + run | 3.7633 | 33.9803 | 9.03× |
| Cold `cargo build` + run | .1830 | 2.0753 | 11.34× |
| `go version` | .0070 | .0977 | 13.93× |
| `jq` filter | .0042 | .0137 | 3.29× |
| `node -e` | .0479 | .2417 | 5.04× |

Mac includes open and close; Alpine includes `chroot` but not Docker RPC. Ratios use unrounded medians. Evidence: `build/perf/quiet-followup-1795211935/`.

## Baseline proposals — retained for context

**Keep npm's file-backed translations across unrelated JIT writes.** In the baseline, 4.82M file-backed block emissions repeated byte-identical code in the **same process**. They took 89% of measured emission time: about **3.94 s of 8.76 s** on the separate wall profile if none of that work had to recur. This is a ceiling, not a speedup. Retiring obsolete CODE marks after a full flush helps, but most repeats remain. The next design should index blocks and incoming edges by guest page. Under the existing mm stop, retire the affected blocks and their indirect entries, restore incoming direct `B` words to their stubs, and leave unaffected blocks published. Keep the conservative fork-shared-arena detach until page ownership is specified. Bound unreclaimed code; the existing full flush remains the fallback. Gate it on a two-thread write/remap test that proves old instructions are never run **and** an unaffected hot block is not retranslated.

**Prototype per-file reuse for Go, not as the npm fix.** Cold `go build` retranslated 169,086 distinct file offsets in multiple processes; the counted emission spent 98.2% of its time on file/offset/bytes keys in processes after the first. The zero-cost ceiling on **translation alone** is **3.40 s of 39.48 s (8.6%)** for Go and **0.265 s of 2.18 s (12.2%)** for Cargo. npm and the three one-shot CLIs have zero within-run cross-process reuse in these samples. A preseeded cache could affect subsequent invocations; that is not measured here.

Start with bounded in-memory block templates on cold misses, attached to the actual executable VMA. Key by file identity, offset, exact source bytes (or a strong digest), translator ABI/options and relevant host ISA features. Relocate guest-PC constants for the actual mapping, rebuild links in the destination arena and use the existing CODE validation, RW/RX views, synchronization and publication order. Don't accept persisted host code from guest-writable storage. Prove net savings after validation, relocation and publication before designing a durable host-only format; wrong-version, same-size changed bytes, changed mapping address and fork/write/remap must all miss or invalidate safely. [FEX-Emu and Box64 references](references.md#performance-follow-up-per-file-translation-reuse) explain the mapping, relocation and compatibility checks; no code was copied.

## Measurement

Apple M4 / macOS 27.0.1. The [Step 8 inputs](step8-results.md#reference-and-inputs) are Alpine 3.24.4/aarch64, Go 1.26.11, Node 24.22.3/npm 11.12.1, Rust/Cargo 1.96.1 and static jq 1.8.1. The Mac runner uses 4 guest CPUs and a 312 MiB pool, except cold Go at **889 MiB**. Go and Cargo use the existing cold build **and run** checks; npm clears npm's cache and uses the live registry. The short checks invoke the ELFs directly. No phone or Android emulator ran.

Two separate Mac runs per row: one with `PL_WALL_PROFILE`, one with `PL_XLAT_PROFILE`. All exited zero. The second changes the emitted indirect lookup code to count probes and records a row per block publication. Neither run is a quiet speed benchmark. The existing `elegant_meitner` libc-test container was active in the Alpine VM during profiling. It was still using about 70% of one CPU after the final profile; it was not paused. **No new quiet Mac/VM ratios were collected.** The prior [Step 8 ratios](step8-results.md#writable-tmpfs-and-node-rerun) also disclose overlap.

### Baseline wall allocation (seconds)

| Exclusive sampler bucket | npm install | Go build | Cargo build | go version | jq | node -e |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Sampled wall | 8.758 | 39.482 | 2.178 | .082 | .433 | .299 |
| Generated code + assembly entry/exit | 1.641 | 22.483 | .402 | .010 | .005 | .085 |
| Dispatcher C | .095 | 1.472 | .021 | .001 | — | .006 |
| Translation | 4.420 | 3.462 | .603 | .009 | .003 | .105 |
| Translator mutex | 1.704 | 3.060 | .032 | .001 | — | .011 |
| Kernel lock | .106 | 6.511 | .077 | .002 | — | .002 |
| Syscall service (inc. nested StoreFs I/O) | .340 | 1.077 | .302 | .006 | — | .026 |
| Fault: anon / file / COW / other | .001 / .089 / — / .030 | .090 / .034 / .011 / .021 | — / .613 / — / .005 | — / .004 / — / — | — / — / — / — | — / .009 / — / — |
| Lease drain, sampled | .011 | .198 | .005 | — | — | — |
| Store I/O outside syscall service | .025 | .041 | .047 | .039 | .415 | .029 |
| Other kernel / no active worker | .077 / .220 | 1.020 / .003 | .070 / — | .010 / — | .010 / — | .026 / — |
| C ABI open / command / close (ms, same profile) | 16 / 8724 / 35 | 19 / 39427 / 65 | 10 / 2120 / 63 | 23 / 35 / 48 | 9 / 9 / 426 | 17 / 262 / 38 |

Each ~1 ms tick is divided among active workers, not added once per worker. Parked workers do not vote except the stopper while it drains. A dash means no samples (not zero cost). The sampler starts inside `pl_open`; do not add runner phases to its buckets. The generated-code row includes inline indirect/TLB checks and `xl_enter`/`xl_leave` register traffic, not just guest instructions. The C dispatcher row covers both direct and indirect fallback; it does **not** time the inline cache independently. Syscall service excludes sleeping between handler retries; it includes nested StoreFs work and, for `execve`, the initial loader in `pl_spawn`.

Largest sampled syscall handlers in each profile (milliseconds; complete per-number rows in raw `.wall` or the `syscalls` summary):

| Workload | Syscall service, largest first |
| --- | --- |
| npm install | `read` 87, `epoll_pwait` 81, `fcntl` 40, `newfstatat` 30, `pread64` 27, `execve` 26 |
| Go build | `read` 227, `write` 206, `clock_gettime` 169, `execve` 109, `nanosleep` 96, `futex` 61 |
| Cargo build | `read` 136, `readv` 92, `writev` 26, `execve` 16, `clock_gettime` 10 |
| go version | `execve` 6 |
| jq | no syscall samples at this resolution |
| node -e | `execve` 21, `munmap` 1.5, `mmap` 1.5, `rt_sigaction` 1.5 |

### Baseline event counts

| Workload | Published blocks | File blocks / distinct file offsets | Offsets in >1 PID / excess first emissions in new PIDs | Indirect miss / probes | Primary block-table miss / lookups |
| --- | ---: | ---: | ---: | ---: | ---: |
| npm install | 5,389,401 | 5,053,566 / 234,471 | 0 / 0 | 8.86M / 47.75M (18.6%) | 5.40M / 13.18M (41.0%) |
| Go build | 13,426,018 | 13,423,231 / 264,042 | 169,086 / 12,877,893 | 303.94M / 2930.54M (10.4%) | 13.84M / 321.37M (4.3%) |
| Cargo build | 501,577 | 501,402 / 295,886 | 44,011 / 172,782 | 1.56M / 22.60M (6.9%) | 520k / 2.01M (25.9%) |
| go version | 14,879 | 14,875 / 14,875 | 0 / 0 | 8,332 / 54,684 (15.2%) | 15,326 / 21,442 (71.5%) |
| jq | 5,083 | 5,083 / 5,083 | 0 / 0 | 10,073 / 145,849 (6.9%) | 5,191 / 13,673 (38.0%) |
| node -e | 105,373 | 105,091 / 77,151 | 0 / 0 | 331k / 3.39M (9.8%) | 107k / 421k (25.5%) |

PID means process, not task or arena. Attribution uses mapped file identity (device, inode, size, mtime, ctime, revision) and VMA file offset while the worker still holds its lease. The analyzer also groups by a fingerprint of the consumed guest bytes; all multi-PID offset counts above agree with the corresponding byte-key counts. The Go compiler alone accounts for 151,692 of Go's multi-PID offsets; Alpine's LLVM library accounts for 32,188 of Cargo's. Anonymous JIT code and ELF tails copied into anonymous pages are not attributed to a file. Also excluded: hits in a fork-shared arena or the existing whole-image cache; those are not emissions. Block-table misses may succeed on recheck, fault or find a full arena instead of emitting; direct fallback exits are a separate counter (Go 10.39M, npm 4.24M, Cargo 328k).

| Workload | Guest fault work: anon / file / COW | Stops / stops with runner | Summed elapsed / drain (ms) | Largest drain causes (stop count; drain ms) |
| --- | ---: | ---: | ---: | --- |
| npm install | 28,471 / 8,452 / 411 | 9,120 / 1,841 | 60.5 / 26.5 | `munmap` 5,925; 19.7. Write fault 291; 2.9. CODE prepare 667; 2.5. |
| Go build | 1,084,217 / 582,476 / 130,918 | 17,653 / 10,726 | 1823 / 1225 | Signal 10,836; 1061. `mmap` 1,156; 58. `clone` 900; 49. |
| Cargo build | 14,224 / 61,707 / 7,710 | 2,016 / 287 | 10 / 4.5 | `madvise` 1,081; 2.3. `munmap` 206; 1.1. `mprotect` 29; 0.4. |
| go version | 305 / 1,310 / 342 | 10 / 5 | .186 / .092 | `clone` 3; .068. Signal 3; .024. |
| jq | 172 / 176 / 6 | 0 / 0 | 0 / 0 | None. |
| node -e | 3,879 / 5,171 / 401 | 3,139 / 62 | 2.53 / .73 | `munmap` 1,029; .61. `mremap` 2,048; .038. |

Fault counts are from translator exits, not faults serviced on behalf of a syscall. A file fault followed by a copy can count once in each kind; permission-only upgrades, CODE prepare and fault handling overhead fall in `fault_other`. The stop sums include time overlapping other address spaces; only the sampled drain belongs in the wall allocation. Kernel lock contention sums are overlapping too (Go 48.92 task-seconds, versus 6.51 sampled wall seconds).

## What to try, in order

- **npm:** arena invalidation/re-emission first (50% translation, 19% translator mutex). The code-write stops themselves drained just milliseconds. Don't spend the budget reducing stop handshakes for this workload.
- **Go:** generated execution and boundary traffic are the largest bucket (57%); the kernel lock is next (16%). One block-table miss per 23 dispatcher probes, and 304M indirect-cache misses, make a cheaper indirect hit-on-fallback path more promising than additional direct links alone. The latter can only address a small fraction of the observed exits. Keep the single-lock/lease rules; profile its hot callers before proposing any split. Cross-process translation reuse is smaller but directly attributable (8.6% translation-only ceiling) and could also reduce mutex pressure; don't add that pressure to the ceiling.
- **Cargo:** file faults (28%), then translation (28%). Compare resident snapshot hits vs real page fills before selecting batching/readahead; the counts include both. Per-file reuse removes at most the measured cross-process fraction, not all translation.
- **Short starts:** fix store startup/close first where it dominates (`jq`, `go version`). For Node, translation accounts for 35% and generated execution for 28%; cold one-shot per-file reuse within the same command has nothing to hit. Avoid extrapolating a single sub-10 ms runner phase or one slow checkpoint to a quiet ratio.

## Small changes and checks

**Retire obsolete CODE marks when the mm flushes or detaches its entire arena.** This uses the same stopped path and leaves frame identity and guest permissions unchanged. The failing Rust test observes stale protection after a detach; with the fix the detached mm no longer needs code invalidation for that write, while a sibling's bound arena and marks survive. The test also exercises in-place flush. Separate npm profiles: CODE-write exits **281 → 229**, byte-identical same-process file repeats **4,819,095 → 4,352,824**, sampled translation **4.420 → 4.160 s**. A repeat using frozen dylibs also saw fewer CODE writes (**252 → 208**) and less sampled translation (**4.361 → 3.972 s**). The Node `-e` control still reported two CODE writes and printed `6`. The full flush still scans resident PTEs and the remaining repeats still need a separate design.

**Don't rewrite an unchanged StoreFs resolver file at open.** Return without a write only for the regular StoreFs file with identical bytes; keep the previous update/error behavior for other cases. The failing test appended 242 bytes to an already-clean journal. With the fix the journal remains empty and the marker stays present. A same-length change still persists across close and reopen.

Five serial, alternating, frozen **profiled** pairs per short command. Every run exited zero and A/B stdout matched. These are diagnostics, not quiet speed claims. The close phase is the most consistent change; the command phase medians do not necessarily sum to the total median.

| Case | Runner total, before → after (ms, median [range]) | Close phase, before → after (ms, median) |
| --- | --- | ---: |
| go version | 96.4 [78.7–132.7] → 44.3 [41.9–46.3] | 42.6 → 1.2 |
| jq | 53.7 [46.2–65.3] → 13.4 [12.8–13.6] | 35.6 → 0.4 |
| node -e | 287.7 [271.0–315.6] → 238.7 [235.8–270.0] | 33.0 → 2.2 |

`make check` passed for each change, including the Mac native-instruction oracle, 58 Rust tests on the final code, C ABI/guest fixtures and the Android cross-build. Nothing ran on Android.

## Reproduce

Use the Mac stores and VM roots from [Step 8](step8-results.md#how-to-rerun). Work on clones of the guest stores. Freeze the runner alongside its dylib; a copy of the runner alone still loads Cargo's absolute install name. No emulator/phone and no other benchmark running during quiet samples. The driver checks for emulators and resets build artifacts outside the measured command; verify the statuses and compare output before comparing times. Direct CLI mode deliberately skips the Step 8 shell wrapper.

```sh
scratch=$(mktemp -d "$PWD/build/perf.XXXXXX")
for lang in node go rust bare; do cp -cR "build/step8/$lang-full" "$scratch/$lang-full"; done
bash scripts/perf-freeze-runner.sh "$scratch/runner"
export STEP8_RUNNER="$scratch/runner/run" STEP8_DIRECT_SHORT=1
run() {
  local mode=$1
  STEP8_MODE=$mode STEP8_RESULTS="$scratch/$mode" bash scripts/step8-pairs.sh "$scratch" npm-install cargo-build go-version jq node
  STEP8_MODE=$mode STEP8_RESULTS="$scratch/$mode" STEP8_MIB=889 bash scripts/step8-pairs.sh "$scratch" go-build
}
export STEP8_REPS=1 STEP8_MAC_ONLY=1 PL_MEMORY_PROFILE_SUMMARY=1
run profile && run counts
python3 scripts/perf-profile.py "$scratch/profile/go-build.1.wall" "$scratch/counts/go-build.1.counts"
# Separate quiet paired series, once the host and VM are idle:
unset STEP8_MAC_ONLY PL_MEMORY_PROFILE_SUMMARY
STEP8_REPS=3 run quiet
```

Local raw evidence: `build/perf/baseline/{profile,counts,frozen-npm}` and the six JSON summaries; `build/perf/retire-code/`, `build/perf/resolver/frozen-ab/` and `build/perf/{clear-code-red,dns-red}.log`. The count traces for builds can be over 1 GiB uncompressed. `perf-profile.py` accepts gzip and emits per-file totals, each sampled syscall, and every stop cause. It scales the share of timed emission in later PIDs by the **separate** emission wall bucket, not by the counted run's latency.
