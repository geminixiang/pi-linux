# How other projects solve the same problems

Design decisions that drew on other open-source projects, under the rule at the end of [probe.md](probe.md). Sources are documentation or, for permissively licensed projects, source code read to understand the approach; nothing is copied.

## Threads and the code cache (design.md §3 "Code arenas and threads", 2026-11-20)

| Project | Licence | What it does | Source |
| --- | --- | --- | --- |
| QEMU, user-mode TCG | GPL (docs only) | All threads share translated blocks; code generation is serialised by one lock (`mmap_lock`); `goto_tb` slots are patched to link blocks and the jump target is written atomically; lookups are lock-free. The same shape as our decision. | [multi-thread TCG](https://www.qemu.org/docs/master/devel/multi-thread-tcg.html), [TCG](https://www.qemu.org/docs/master/devel/tcg.html), [remove tb_lock (2018)](https://lists.gnu.org/archive/html/qemu-devel/2018-06/msg04068.html) |
| FEX-Emu | MIT | Moved in June 2025 (FEX 2506) from per-thread code buffers to one shared code buffer with an atomic allocator, so a block compiled by one thread is used by all and outlives it; per-thread L1/L2 lookup caches over a shared guest-to-host map. They used the option we rejected and replaced it. | [FEX 2506](https://fex-emu.com/FEX-2506/), `FEXCore/Source/Interface/Core/SharedCodeBufferManager.h`, `LookupCache.h` |
| Box64 | MIT | Blocks shared process-wide, published by compare-and-swap into a jump table keyed by guest address; a mutex only around block creation; linking goes through the jump table so invalidation resets one entry instead of finding incoming branches. The alternative we rejected for speed; worth measuring in the performance step. | `src/dynarec/dynablock.c` |
| dynarmic | 0BSD | One JIT instance per guest core; a code cache is not run concurrently; patches and unpatches recorded branch sites. A different setting (console emulators). | `src/dynarmic/backend/x64/emit_x64.cpp` |
