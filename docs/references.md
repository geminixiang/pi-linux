# Clean-room rule and references

## Clean-room rule

The user decided on 2026-11-20 that design decisions may refer to how other open-source projects solve the same problem.

- **Permissively licensed projects** (for example FEX-Emu and Box64, MIT; dynarmic, 0BSD; gVisor, Apache-2.0; Fuchsia Starnix, BSD; LLVM, Apache-2.0 with LLVM exception): their documentation, papers and source code may be read to understand an approach. A design decision that draws on one names it below. We write our own code and do not copy from these projects.
- **GPL projects** (for example QEMU, Linux, iSH, Valgrind, proot): documentation, design notes and papers only, not their source code.
- **Appine (AGPL).** Do not read Appine. The clean-room rule excludes it because pi-linux started from its idea.
- Never read `/tmp/research`.

The code of pi-linux is MIT-licensed and must stay that way.

## Threads and the code cache

For [design.md](design.md#code-arenas-and-threads) (2026-11-20).

| Project | Licence | What it does | Source |
| --- | --- | --- | --- |
| QEMU, user-mode TCG | GPL (docs only) | All threads share translated blocks; code generation is serialised by one lock (`mmap_lock`); `goto_tb` slots are patched to link blocks and the jump target is written atomically; lookups are lock-free. pi-linux chose the same code-sharing and linking model. | [multi-thread TCG](https://www.qemu.org/docs/master/devel/multi-thread-tcg.html), [TCG](https://www.qemu.org/docs/master/devel/tcg.html), [remove tb_lock (2018)](https://lists.gnu.org/archive/html/qemu-devel/2018-06/msg04068.html) |
| FEX-Emu | MIT | Moved in June 2025 (FEX 2506) from per-thread code buffers to one shared code buffer with an atomic allocator, so a block compiled by one thread is used by all and outlives it; per-thread L1/L2 lookup caches over a shared guest-to-host map. pi-linux rejected the per-thread design that FEX-Emu replaced. | [FEX 2506](https://fex-emu.com/FEX-2506/), `FEXCore/Source/Interface/Core/SharedCodeBufferManager.h`, `LookupCache.h` |
| Box64 | MIT | Blocks shared process-wide, published by compare-and-swap into a jump table keyed by guest address; a mutex only around block creation; linking goes through the jump table so invalidation resets one entry instead of finding incoming branches. pi-linux rejected jump-table linking because it adds a load and an indirect branch to every hot forward edge. | `src/dynarec/dynablock.c` |
| dynarmic | 0BSD | One JIT instance per guest core; a code cache is not run concurrently; patches and unpatches recorded branch sites. dynarmic targets console emulators. | `src/dynarec/backend/x64/emit_x64.cpp` |

## Platform contracts

- **Arm concurrent code modification and migration.** [Arm ARM, DDI0487](https://developer.arm.com/documentation/ddi0487/latest/) (concurrent modification and execution of instructions; context synchronization events), [SCTLR_EL1.EOS](https://developer.arm.com/documentation/ddi0601/latest/AArch64-Registers/SCTLR-EL1--System-Control-Register--EL1-), [Arm caches and self-modifying code](https://developer.arm.com/community/arm-community-blogs/b/architectures-and-processors-blog/posts/caches-self-modifying-code-working-with-threads), [Linux arm64 sync-core support](https://github.com/torvalds/linux/blob/master/Documentation/features/sched/membarrier-sync-core/arch-support.txt), and [XNU arm64 switch/exception return](https://github.com/apple-oss-distributions/xnu/blob/main/osfmk/arm64/pcb.c).
- **ELF HWCAPs and process metadata.** [Linux arm64 ELF HWCAPs](https://docs.kernel.org/arch/arm64/elf_hwcaps.html) (separate SHA-256 and SHA-512 bits); [`proc_pid_stat(5)`](https://man7.org/linux/man-pages/man5/proc_pid_stat.5.html) (field 20 `num_threads`); [`proc_pid_auxv(5)`](https://man7.org/linux/man-pages/man5/proc_pid_auxv.5.html) (without it, Go's [`x/sys/cpu`](https://github.com/golang/sys/blob/master/cpu/cpu_linux_arm64.go) assumes ID-register emulation); libuv's [`uv_setup_args`](https://github.com/libuv/libuv/blob/v1.x/src/unix/proctitle.c) (expects ascending exec string addresses).
- **Sockets and waits.** Linux [`select(2)`](https://man7.org/linux/man-pages/man2/select.2.html) (`pselect6` signal mask, raw timeout writeback) and [`recvmsg(2)`](https://man7.org/linux/man-pages/man2/recvmsg.2.html) (`MSG_TRUNC`); [Darwin `tcp(4)`](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/man/man4/tcp.4) (`TCP_NOPUSH` is not Linux `TCP_CORK`, so Darwin leaves it off the host socket).
- **StoreFs orphans.** [ext4 orphan-file documentation](https://www.kernel.org/doc/html/latest/filesystems/ext4/orphan.html).
- **Guest clock vDSO.** Linux [`vdso(7)`](https://man7.org/linux/man-pages/man7/vdso.7.html) (`AT_SYSINFO_EHDR`, `LINUX_2.6.39` symbols), [seqlock documentation](https://docs.kernel.org/locking/seqlock.html), Darwin [`clock_gettime(3)`](https://www.manpagez.com/man/3/clock_gettime/) (`CLOCK_UPTIME_RAW` vs `CLOCK_MONOTONIC`), and gVisor's Apache-2.0 [`vdso/`](https://github.com/google/gvisor/blob/15ac6a3f089f52a0d28b04c494f3dd3b6efed6cd/vdso/BUILD) (freestanding versioned SO with a kernel-managed parameter page; no code copied).
- **Guest JITs and Go preemption.** FEX-Emu (MIT) [FEX-2206](https://fex-emu.com/FEX-2206/), [FEX-2207](https://fex-emu.com/FEX-2207/), [FEX-2501](https://fex-emu.com/FEX-2501/) (self-modifying blocks) and [issue #5901](https://github.com/FEX-Emu/FEX/issues/5901); Box64 (MIT) [`custommem.c`](https://github.com/ptitSeb/box64/blob/main/src/custommem.c), [`signals.c`](https://github.com/ptitSeb/box64/blob/main/src/libtools/signals.c), [`BOX64_DYNAREC_DIRTY`](https://github.com/ptitSeb/box64/blob/main/docs/USAGE.md); Go [`doSigPreempt`](https://go.dev/src/runtime/signal_unix.go).

## Shared file mappings

For [page-cache.md](page-cache.md) (2026-11-21). Read through documentation and search summaries of the linked files; no code was copied.

| Project | Licence | What it does | What page-cache.md takes, and what it does not |
| --- | --- | --- | --- |
| gVisor, tmpfs | Apache-2.0 | Regular file pages live in sentry memory shared by I/O and mappings ([`regular_file.go`](https://github.com/google/gvisor/blob/master/pkg/sentry/fsimpl/tmpfs/regular_file.go)); shrink invalidates beyond-EOF mappings before releasing pages; `Translate` returns `BusError` beyond page-rounded size. | Taken for TmpFs: map the object's own pages; `SIGBUS` on first touch beyond page-rounded EOF. Not taken (decision U1): cross-space invalidation on shrink; touched pages stay mapped and are zeroed in place. |
| gVisor, gofer | Apache-2.0 | Sentry cache of file ranges ([`gofer.go`](https://github.com/google/gvisor/blob/master/pkg/sentry/fsimpl/gofer/gofer.go)) with dirty tracking, write-back and a `MappingSet` ([`mapping_set.go`](https://github.com/google/gvisor/blob/master/pkg/sentry/memmap/mapping_set.go)) for targeted invalidation. | Taken for StoreFs: a kernel-side copy that faults and descriptor writes agree on. Not taken: dirty write-back (StoreFs shared maps are read-only) and `MappingSet` invalidation. |
| Linux | GPL (docs only) | [`mmap(2)`](https://man7.org/linux/man-pages/man2/mmap.2.html), [`mprotect(2)`](https://man7.org/linux/man-pages/man2/mprotect.2.html), [mm-api truncate](https://docs.kernel.org/core-api/mm-api.html). | Defines target semantics and the one intentional shrink deviation. |
| Go toolchain | BSD | Compiler maps `$WORK/bNNN/_pkg_.a` read-only `MAP_SHARED` ([`mapfile_mmap.go`](https://go.dev/src/cmd/compile/internal/base/mapfile_mmap.go)); linker maps output writable `MAP_SHARED` after mode-0 `fallocate` ([`outbuf_mmap.go`](https://go.googlesource.com/go/+/refs/tags/go1.26.11/src/cmd/link/internal/ld/outbuf_mmap.go)). | Workload facts that required live TmpFs shared mappings and writable TmpFs `MAP_SHARED` + mode-0 `fallocate`. |
| FEX-Emu, Box64 | MIT | Guest file `mmap` passes through to host `mmap`. | Not applicable: host `mmap` of store files is rejected ([design.md](design.md#2-guest-address-space-and-memory)). |

## Per-file translation reuse (deferred)

- **FEX-Emu (MIT).** [`SyscallsSMCTracking.cpp`](https://github.com/FEX-Emu/FEX/blob/b4ab98290341630c8dd10b878f7fb51393815d6d/Source/Tools/LinuxEmulation/LinuxSyscalls/SyscallsSMCTracking.cpp#L586) and [`CodeCache.cpp`](https://github.com/FEX-Emu/FEX/blob/b4ab98290341630c8dd10b878f7fb51393815d6d/FEXCore/Source/Interface/Core/CodeCache.cpp#L297) key file-relative blocks by file + ELF build ID and apply relocations on load.
- **Box64 (MIT).** [DynaCache](https://github.com/ptitSeb/box64/blob/3e5a0b5988435843a9a28534c08e97a2d34ed698/docs/USAGE.md#box64_dynacache) and [`dynacache.c`](https://github.com/ptitSeb/box64/blob/3e5a0b5988435843a9a28534c08e97a2d34ed698/src/tools/dynacache.c#L643) validate format, CPU features, page size, path and length, and relocate by mapping delta (checksums cover the cache file, not source content).

## Page-granular code invalidation

For [code-invalidation.md](code-invalidation.md) (2026-11-21). Read through documentation and search summaries; no code was copied.

| Project | Licence | What it does | What code-invalidation.md takes, and what it does not |
| --- | --- | --- | --- |
| QEMU, TCG | GPL (docs only) | [TCG](https://www.qemu.org/docs/master/devel/tcg.html) and [MTTCG](https://www.qemu.org/docs/master/devel/multi-thread-tcg.html): per-page lists of translated blocks; unpatch direct jumps and clear per-vCPU jump caches on invalidation; full flush when code buffer fills. | Taken: page-to-blocks index and full flush on full arena. Not taken: per-page/jump-list locks (our invalidation runs under the mm stop) and incoming-edge unpatching (variant A rejected in favour of variant B). |
| FEX-Emu | MIT | [`LookupCache.h`](https://github.com/FEX-Emu/FEX/blob/main/FEXCore/Source/Interface/Core/LookupCache.h) and [FEX 2506](https://github.com/FEX-Emu/FEX/releases/tag/FEX-2506): page-to-block map, delinkers, never repurposes shared buffer space because threads stay inside translated code; replaces full buffers by reference count. | Taken: page-to-blocks index. Contrast: our mm stop guarantees nobody is in `xl_run`, so no deferred-free reference counts are needed. |
| Box64 | MIT | [`dynablock.c`](https://github.com/ptitSeb/box64/blob/main/src/dynarec/dynablock.c): invalidation redirects at one place per block (jump-table entry) rather than searching every incoming branch; optional source-hash check on re-entry; deferred freeing. | Taken (variant B): redirect at the block's single entry word instead of unpatching incoming edges. Not taken: source-hash revalidation on entry and deferred freeing. |
| dynarmic | 0BSD | [`a32_interface.cpp`](https://github.com/yuzu-mirror/dynarmic/blob/master/src/dynarec/backend/x64/a32_interface.cpp) / [`emit_x64.cpp`](https://github.com/yuzu-mirror/dynarmic/blob/master/src/dynarec/backend/x64/emit_x64.cpp): halt core, invalidate overlapping ranges, do not reclaim piecemeal, full flush when nearly full. | Taken: invalidate while stopped, bound unreclaimed space with full flush instead of piecemeal reuse. Not taken: byte-range tracking (software MMU reports writes by 4 KiB page). |

## Per-address-space lock

For [kernel-lock.md](kernel-lock.md) (2026-11-27).

| Project | Licence | What it does | What kernel-lock.md takes, and what it does not |
| --- | --- | --- | --- |
| Linux | GPL (docs only) | [Process addresses](https://docs.kernel.org/mm/process_addrs.html): `lock_vma_under_rcu()` fast fault path falling back to `mmap_read_lock()`. | Shape: take the narrowest lock (per-space) for simple anonymous/upgrade faults and fall back to the kernel lock for everything else. |
| gVisor | Apache-2.0 | [`pkg/sentry/mm/mm.go`](https://github.com/google/gvisor/blob/master/pkg/sentry/mm/mm.go): `MemoryManager` keeps its own mapping and page-mapping locks separate from the task set's lock in a documented order. | pi-linux uses a separate address-space lock and enforces one order. The kernel lock comes before the space lock, then the pool or file backing lock. pi-linux does not use gVisor's two-level split. |

## Translation cost

For [translation-cost.md](translation-cost.md) (2026-11-27).

| Source | Licence | What it does | What translation-cost.md takes |
| --- | --- | --- | --- |
| dynarmic, [`A64/config.h`](https://github.com/azahar-emu/dynarmic/blob/master/src/dynarec/interface/A64/config.h) | 0BSD | Routes page-crossing accesses to slow paths through the page-table fast path (`only_detect_misalignment_via_page_table_on_page_boundary`). | §4.1: fold the page-crossing check into the TLB tag compare. |
| Tong, Koju, Kawahito, Moshovos, [Optimizing memory translation emulation](https://research.ibm.com/publications/optimizing-memory-translation-emulation-in-full-system-emulators), ACM TACO 2015 | paper | Measures QEMU's software TLB at 38.1% of emulation time and gains 24.4% shortening lookup and refill. | Confirms lookup length and refill rate as the dominant software-MMU targets (§4.1, §4.3). |
| Zeng, Tan, Morrisett, [Combining CFI and static analysis for efficient data sandboxing](https://scispace.com/pdf/combining-control-flow-integrity-and-static-analysis-for-5075qcubrr.pdf), CCS 2011 | paper | Eliminates redundant sandbox checks off a common base (including stack accesses). | §4.2: share one check across accesses off an unchanged base within a block. |
| FEX-Emu, [`LookupCache.h`](https://github.com/FEX-Emu/FEX/blob/main/FEXCore/Source/Interface/Core/LookupCache.h) | MIT | Inline thread-local L1 + assembly L2 lookup before falling back to C. | §4.5: walk the hash chain in assembly without a full register-save exit. |
| Box64, [`USAGE.md`](https://github.com/ptitSeb/box64/blob/main/docs/USAGE.md) `BOX64_DYNAREC_CALLRET` | MIT | Skips the jump table on returns with fallback on mismatch. | §4.6: return-address prediction with fallback to ordinary lookup. |
| Hiser et al., [Evaluating indirect branch handling mechanisms](https://web.eecs.umich.edu/~profmars/wp-content/papercite-data/pdf/hiser07cgo.pdf), CGO 2007 | paper | Compares indirect-branch caches, sieves and inline caches; optimal choice is host-dependent. | §4.6: measure any return predictor on the S24, not only the Mac. |
