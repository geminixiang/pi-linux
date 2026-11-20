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

## Step 8: guest JITs and Go preemption

- **FEX-Emu (MIT), guest code writes.** Its [memory tracking mode](https://fex-emu.com/FEX-2206/) detects writes to translated pages and invalidates stale code. It also [tracks pages during translation](https://fex-emu.com/FEX-2207/) and [handles a write to later instructions in the currently running block](https://fex-emu.com/FEX-2501/). pi-linux uses software PTEs, not host page faults, and keeps its existing whole-arena flush and block-level rule for this probe.
- **Box64 (MIT), guest code writes.** [`protectDB`/`unprotectDB`](https://github.com/ptitSeb/box64/blob/main/src/custommem.c) manage write protection on translated guest code and mark affected blocks. [`BOX64_DYNAREC_DIRTY`](https://github.com/ptitSeb/box64/blob/main/docs/USAGE.md) documents the trade-off for permitting potentially dirty blocks. The useful comparison is invalidation scope; the host-fault mechanism is not a fit for pi-linux's software MMU.
- **Go signals are not code writes.** Go's [`doSigPreempt`](https://go.dev/src/runtime/signal_unix.go) handles `SIGURG` by changing the saved context when it can inject `asyncPreempt`. Box64's [signal wrapper](https://github.com/ptitSeb/box64/blob/main/src/libtools/signals.c) recovers guest PC from an interrupted translated block, builds guest `ucontext`, and has a resume path for handler-edited state. FEX's [issue #5901](https://github.com/FEX-Emu/FEX/issues/5901) reports stale syscall state producing the wrong saved SP on later asynchronous delivery, with a Go preemption reproduction reported in the thread. That is an upstream report, not a pi-linux failure or an upstream fix. The corresponding pi-linux probe uses a call-free Go loop and checks that a sleeping goroutine resumes with `GOMAXPROCS=1`.
- **Linux process metadata.** [`proc_pid_auxv(5)`](https://man7.org/linux/man-pages/man5/proc_pid_auxv.5.html) exposes the exec-time ELF auxiliary vector. Without it, Go's [`x/sys/cpu` fallback](https://github.com/golang/sys/blob/master/cpu/cpu_linux_arm64.go) can assume a recent kernel emulates ID-register reads. pi-linux exposes the same auxv bytes already written to the guest stack instead of advertising ID-register emulation. libuv's [`uv_setup_args` and `uv_set_process_title`](https://github.com/libuv/libuv/blob/v1.x/src/unix/proctitle.c) depend on the Linux ordering of exec strings; the loader lays out those strings in ascending addresses.

## Step 8 follow-up: shared file mappings

- **gVisor (Apache-2.0):** [`memmap.Mappable`](https://github.com/google/gvisor/blob/master/pkg/sentry/memmap/memmap.go) separates mapping lifetime (`AddMapping`/`RemoveMapping`/invalidation) from fault translation. [Sentry tmpfs](https://github.com/google/gvisor/blob/master/pkg/sentry/fsimpl/tmpfs/regular_file.go) translates offsets to the same `MemoryFile` pages used by regular-file I/O. [Sentry gofer](https://github.com/google/gvisor/blob/master/pkg/sentry/fsimpl/gofer/regular_file.go) can translate through a host mapping fd or use Sentry-cached pages; for the latter it tracks mapped ranges and keeps those pages resident. For pi-linux, the pertinent precedent is shared backing and mapping lifetime, not host mmap: the software MMU must keep guest frames in its own pool. No gVisor code was copied.
