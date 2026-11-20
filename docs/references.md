# How other projects solve the same problems

Design decisions that drew on other open-source projects, under the rule at the end of [probe.md](probe.md). Sources are documentation or, for permissively licensed projects, source code read to understand the approach; nothing is copied.

## Threads and the code cache (design.md §3 "Code arenas and threads", 2026-11-20)

| Project | Licence | What it does | Source |
| --- | --- | --- | --- |
| QEMU, user-mode TCG | GPL (docs only) | All threads share translated blocks; code generation is serialised by one lock (`mmap_lock`); `goto_tb` slots are patched to link blocks and the jump target is written atomically; lookups are lock-free. The same shape as our decision. | [multi-thread TCG](https://www.qemu.org/docs/master/devel/multi-thread-tcg.html), [TCG](https://www.qemu.org/docs/master/devel/tcg.html), [remove tb_lock (2018)](https://lists.gnu.org/archive/html/qemu-devel/2018-06/msg04068.html) |
| FEX-Emu | MIT | Moved in June 2025 (FEX 2506) from per-thread code buffers to one shared code buffer with an atomic allocator, so a block compiled by one thread is used by all and outlives it; per-thread L1/L2 lookup caches over a shared guest-to-host map. They used the option we rejected and replaced it. | [FEX 2506](https://fex-emu.com/FEX-2506/), `FEXCore/Source/Interface/Core/SharedCodeBufferManager.h`, `LookupCache.h` |
| Box64 | MIT | Blocks shared process-wide, published by compare-and-swap into a jump table keyed by guest address; a mutex only around block creation; linking goes through the jump table so invalidation resets one entry instead of finding incoming branches. The alternative we rejected for speed; worth measuring in the performance step. | `src/dynarec/dynablock.c` |
| dynarmic | 0BSD | One JIT instance per guest core; a code cache is not run concurrently; patches and unpatches recorded branch sites. A different setting (console emulators). | `src/dynarmic/backend/x64/emit_x64.cpp` |

## Step 6 platform contracts

- [Linux arm64 ELF HWCAPs](https://docs.kernel.org/arch/arm64/elf_hwcaps.html): capability names and meanings, including separate SHA-256 and SHA-512 bits.
- Linux [`select(2)`](https://man7.org/linux/man-pages/man2/select.2.html) and [`recvmsg(2)`](https://man7.org/linux/man-pages/man2/recvmsg.2.html): `pselect6`'s pointer-plus-size signal mask, raw timeout writeback, and the two meanings of `MSG_TRUNC`.
- [Darwin `tcp(4)`](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/man/man4/tcp.4) documents `TCP_NOPUSH`; it is a mapping for the trace, not identical to Linux `TCP_CORK`. No third-party implementation code was used.

## Step 7 platform contracts

- Linux [`proc_pid_stat(5)`](https://man7.org/linux/man-pages/man5/proc_pid_stat.5.html): field 20 is `num_threads`. The guest reports membership from its own thread groups, not host threads.
