# pi-linux design: the shape before step 2

Written 2026-11-18, after probe 1 (1.799× native on the S24). This document fixes the structure that step 2 and later steps build on. It changes no code. Numbers marked *measured* come from Appendix A (Alpine 3.24.4 aarch64, the S24, the development Mac); everything else is a design choice or an estimate and is labelled as such.

## Summary

| # | Question | Decision |
| --- | --- | --- |
| 1 | Language, layout | Translator stays C11 + assembly (`xlat/`). The Linux layer is Rust (`kernel/`). Rust calls `xl_run(cpu)`; the translator never calls Rust, it returns an event (syscall, fault, undefined instruction, poll). |
| 2 | Memory | Guest pages are always 4 KiB. All guest memory lives in one reserved host pool of 4 KiB frames. A 3-level software page table per address space maps guest page → frame; the per-thread software TLB of probe 1 caches it. Fork is copy-on-write by frame reference count. Files reach memory through a page cache, never through host `mmap` of the file. |
| 3 | Processes | One host thread per guest thread. One lock for all kernel state. Translated code runs without the lock, holding a *run lease* on its address space; a mapping change that removes or weakens access revokes the leases of sibling threads first. Signals and stops are taken at safe points: every backward direct branch and every indirect branch polls one byte. |
| 4 | Files | An object store: file contents are host files named by inode number, all names and metadata live in our own journalled table. Step 2 uses a simpler pass-through of a host directory behind the same VFS interface; the pass-through stays as the way to mount pi's host directories. |
| 5 | Translator | Table-driven decoder that only executes words it recognises; a new register map (7 spilled registers that 1–2% of instructions reference, instead of 29–36% today, *measured*); FP/SIMD state mapped 1:1; exclusives emulated with compare-and-swap; system registers and PAC handled by rewrite; anything else becomes a precise guest `SIGILL` plus a log record. |
| 6 | Testing | The host CPU is the oracle for single instructions (same ISA). Whole programs are compared against native runs: under adb on the S24 and in a Linux VM on the Mac. The kernel is a deterministic state machine that is unit-tested without the translator. |
| 7 | Embedding | A C ABI of about 15 functions: open an instance, spawn with argv/cwd/env and three host file descriptors, wait, kill, and file operations. The library never calls into pi. Recommendation to pi: host it in a separate manifest-declared service process. |
| 8 | Order | Step 2 (split into three) → in-app and 16 KiB → writable store and the busybox test suite → threads → network and crypto → `apk add python3 git curl`. |

What I am least sure of, in order of how much damage a wrong guess does:

1. Whether an ordinary app process may map the same memory writable in one place and executable in another (the design needs it once several threads share a code cache). Probe 1 only ran as the adb shell user. This is cheap to test and is the first thing in step 2.
2. How long translation takes when a program starts. Probe 1 translated 10–42 blocks per run; `busybox sh` scripts and `apk` scripts start many programs. Not measured.
3. The cost of the poll at backward branches. Estimated at a few percent, not measured.
4. The register map. The choice rests on static counts; hot loops may differ (musl's `memcpy` uses x6–x14).
5. The long tail in libpython, libcrypto and git: 116,440 of 5.09 M instruction words in the final package set are not decoded by probe 1 (*measured*), in the classes listed in §5.

### Terms

- **guest**: the Linux program and everything it sees. **host**: Android or macOS and pi's process.
- **task**: one guest thread; it owns a `Cpu` and runs on its own host thread. **process**: a thread group.
- **mm**: one guest address space (mappings, page table, code cache). Tasks of one process share an mm; `vfork` children share it too.
- **frame**: 4 KiB of host memory in the pool, with a reference count.
- **safe point**: a place in translated code where the full guest state is in `Cpu` and host registers as the guest would see it between two instructions.
- **run lease**: the right of a task to be inside translated code of its mm.

### Properties the whole design keeps

- P1. Translated code reads and writes only pool frames, through TLB entries that the refill path checked to lie in the pool. A wild guest pointer is a page-table miss and becomes a guest `SIGSEGV`.
- P2. Guest memory semantics never depend on host page faults, host `mprotect` or host signals. This is what makes 4 KiB guest pages work on 16 KiB hosts and keeps us out of ART's signal handling.
- P3. A 32-bit word is executed on the host only if the decoder recognised it. Unknown words are never copied.
- P4. Host x18 is never read or written by generated code or assembly stubs.
- P5. The guest layout is deterministic: no address randomisation, fixed bases. We are not a security boundary, and identical addresses make differential runs comparable.

## 1. Language and module layout

**Decision.** Keep the translator in C11 and aarch64 assembly. Write the Linux layer in Rust with `std` and the `libc` crate as the only dependency. Deliver one library (`libpilinux.so` for Android, a static library and a command-line driver for tests).

```
xlat/                C11 + asm, builds libxlat.a
  include/xlat.h       the only header the Linux layer sees
  cpu.h                Cpu layout, shared with assembly
  decode.c             word -> instruction class (also used by the census tool)
  emit.c mem.c branch.c sys.c fpsimd.c    one file per class family
  cache.c              code arena, block table, chaining, flush
  mmu.c                TLB refill (walks the page table), cross-page helper
  entry.S              enter, leave, helper stubs, compare-and-swap stubs
  host_android.c host_darwin.c            executable memory, cache flush
kernel/              Rust crate, staticlib + rlib
  src/abi/             Linux aarch64 numbers and struct layouts
  src/task/            Task, Process, run loop, clone, exec, exit, wait
  src/mm/              Mm, Vma, page table, frame pool, fault, user copy, page cache
  src/signal/  src/fs/  src/net/  src/loader/  src/syscall/
  src/host/            the only place that calls the host OS (android.rs, darwin.rs)
  src/xl.rs            hand-written mirror of xlat.h
  src/api.rs           extern "C" pl_* functions
include/pilinux.h    embedding ABI (§7)
cli/                 `pilinux run|census|fsck`, used by tests on the Mac and under adb
tests/ bench/        guest programs, transcripts, golden outputs
probe/               frozen; removed once xlat/ reproduces its numbers
```

The top-level `Makefile` stays the entry point. It compiles `xlat/` with NDK clang or Apple clang, then runs `cargo build --target aarch64-linux-android` or `aarch64-apple-darwin` with a five-line `build.rs` that links `libxlat.a`. No bindgen, no `cc` crate, no cargo-ndk.

### The boundary

Rust owns threads, control flow and all policy. The translator is a library with no knowledge of Linux.

```c
typedef struct XlCpu XlCpu;       /* guest registers, TLB, indirect cache; one per task */
typedef struct XlCache XlCache;   /* code arena + block table; one per mm in step 2 */
enum XlExit { XL_SYSCALL, XL_FAULT, XL_UNDEF, XL_BRK, XL_POLL, XL_CODE_WRITABLE, XL_CACHE_FULL };

XlCache *xl_cache_new(size_t max_bytes);
void     xl_cache_flush(XlCache *);            /* caller guarantees no task is inside */
void     xl_cache_free(XlCache *);
void     xl_cpu_bind(XlCpu *, const uint64_t *pt_root, XlCache *);  /* flushes TLB and indirect cache */
enum XlExit xl_run(XlCpu *);                   /* returns with the guest state precise in XlCpu */
void     xl_tlb_flush(XlCpu *);                /* by the owner, or by anyone while the owner holds no lease */
void     xl_tlb_flush_range(XlCpu *, uint64_t start, uint64_t len);
void     xl_kick(XlCpu *);                     /* any thread: make the task leave at its next safe point */
int      xl_classify(uint32_t word);           /* decoder class, or XL_CLASS_UNKNOWN */
int      xl_abi_check(const uint32_t *offsets, size_t n);  /* layout of XlCpu as Rust believes it */
```

- **Who calls whom.** Rust calls these functions. C calls nothing in Rust: no callbacks, no function pointers into the kernel. Every event leaves through the return value of `xl_run`, with details in `XlCpu` (`pc`, `fault_addr`, `fault_access`, `insn`).
- **A system call.** `SVC` ends the block; the stub stores `pc + 4`, saves the mapped registers and the FP/SIMD state, restores the host FPCR, and `xl_run` returns `XL_SYSCALL`. Rust reads `x8` and `x0`–`x5` from `XlCpu`, runs the handler, writes `x0`, and calls `xl_run` again. Cost is one full save and restore of 31 general and 32 vector registers (about 35 pair instructions each way), paid only per system call.
- **A memory fault.** The inline TLB check misses and calls the refill helper (C, built `-mgeneral-regs-only`, so it needs no FP/SIMD save). The helper walks the page table, which is a plain array structure whose layout both sides know (§2). If the entry allows the access, it fills the TLB and returns to translated code. Otherwise it stores the address, the access kind and the guest pc of the faulting instruction, leaves translated code, and `xl_run` returns `XL_FAULT`. Rust maps the page or posts `SIGSEGV`, then calls `xl_run`, which re-executes the instruction.
- **The guest pc of a fault** costs nothing on the hot path. The access descriptor that the cold path already loads carries the instruction's index in its block (blocks are at most 64 instructions); the block is found from the host return address by binary search over the arena, which is append-only and therefore sorted.
- **Precision rule.** An instruction changes guest-visible state only after all of its address translations succeeded. Probe 1 already does this: writeback follows the access, a cross-page store checks both pages before committing.
- **Two exit depths.** Looking up an already-translated block after an indirect-cache miss saves general registers only and stays in general-regs-only C. Translating a new block, taking a lock or returning to Rust saves the 32 vector registers first, because libc and Rust may use them.
- **Reading guest code** during translation goes through the same page table. A missing code page returns `XL_FAULT` with an execute access, like any other fault.

`XlCpu` is mirrored by hand in `kernel/src/xl.rs` as a `#[repr(C)]` struct. `xl_abi_check` compares offsets at start and refuses to run on a mismatch.

### Why, and what I rejected

- **All C.** One toolchain, and probe 1 is C. Rejected for the Linux layer because that layer is where shared, long-lived, cross-referenced state lives: descriptor tables, the process tree, the mount and inode tables, signal queues. Its typical bugs (use after free, a forgotten lock, an unchecked user length) corrupt pi's process. Rust removes most of them at compile time, and with one kernel lock (§3) a `&mut Kernel` is the proof that the lock is held.
- **All Rust, translator included.** Rejected because the translator's bugs are wrong encodings, which Rust does not catch; the emitter would be `unsafe` bit arithmetic either way. Rewriting it would also discard the measured baseline. The assembly stubs stay assembly in any language.
- **C++, Zig, Go, Kotlin.** No advantage over C for the translator. Go and the JVM bring a runtime with its own signal handling and threads into the process, which conflicts with P2.
- **Callbacks instead of return events** (the C dispatcher calls `on_syscall`, `on_fault`). Equivalent in power. Rejected because exec, exit, signal delivery and lease handling are then ordinary Rust control flow around one call, and because no Rust frame ever sits below a C frame, so a Rust panic never unwinds through C.

**Panic policy.** Rust is built with `panic = "unwind"`. Each task's loop iteration, each `pl_*` call and the timer thread run inside `catch_unwind` (§7).

**What would change this.** If pi mobile's build cannot take a prebuilt `.so` produced by a Rust toolchain, the Linux layer falls back to C behind the same `xlat.h` and `pilinux.h`. Size estimate for the Rust part, not measured: 0.4–0.8 MiB stripped with `opt-level = "s"` and LTO.

## 2. The guest address space and memory

**Decision.** Guest memory is a small virtual-memory system of our own: a frame pool, a per-mm list of mappings, a per-mm page table, and a page cache for files. The host's MMU is used only to back the pool.

### Guest view

- Page size 4 KiB on every host; `AT_PAGESZ = 4096`. The translation is in software, so a guest page is any 4 KiB of host memory and needs no host alignment.
- Address space 39 bits (512 GiB), so the page table has three levels of 9 bits. Guests cannot rely on more: Linux can be built with 39-bit user addresses on aarch64, and the S24's kernel is (*measured*).
- Fixed layout (P5):

| Guest range | Use |
| --- | --- |
| `0x00_0000_0000`–`0x00_0000_FFFF` | never mapped |
| link address | non-PIE executables (`ET_EXEC`) |
| `0x10_0000_0000` | PIE main image; `brk` heap starts at the next page after its last segment |
| `0x70_0000_0000` | program interpreter (`ld-musl`) |
| below `0x6F_FFFF_F000`, top-down | `mmap` without a fixed address |
| ends at `0x7F_FFFF_0000` | main stack, grows down on fault, 8 MiB limit |
| `0x7F_FFFF_0000` | one read-execute page holding the signal-return trampoline (there is no vDSO) |

### Frame pool

```rust
struct FramePool { base: *mut u8, nframes: u32, refs: Box<[u32]>, free: Vec<u32>, high_water: u32 }
```

- One `mmap(PROT_READ|PROT_WRITE, MAP_PRIVATE|MAP_ANONYMOUS|MAP_NORESERVE)` of `ram_bytes` at instance start. Default 1 GiB, set by pi; 4 bytes of reference count per frame is 1 MiB per GiB. A 39-bit host has room for this.
- Frame `n` is at `base + n * 4096`. The pool is never unmapped while the instance lives. A stale host pointer held by another thread, or by the kernel in the middle of a copy, therefore always points at valid memory: a guest race stays a guest race.
- Fresh frames come zeroed from the host; recycled frames are cleared on allocation. Free memory goes back to the host with `madvise(MADV_DONTNEED)` over runs of whole host pages. On a 16 KiB host that needs four adjacent free frames, so the allocator hands out the lowest free frame first. How well that compacts is not measured.
- When the pool is exhausted the kernel first drops clean page-cache frames, then kills the faulting process with `SIGKILL` and logs it. `mmap` itself does not account memory.

### Mappings and page table

```rust
struct Mm {
    pt_root: *mut u64,                 // 512 entries, a pool frame
    vmas: BTreeMap<u64, Vma>,          // keyed by start; the truth about what is mapped
    brk_start: u64, brk: u64, mmap_top: u64,
    cache: *mut XlCache,
    tasks: Vec<TaskId>, leases: u32, stop: bool,
}
struct Vma { start: u64, end: u64, prot: u8, shared: bool, grows_down: bool,
             backing: Backing /* Anon | File { inode, pgoff } */ }
```

A page-table entry is one `u64`. Tables are pool frames and are freed only when the mm dies.

| Bits | Meaning |
| --- | --- |
| 0, 1, 2 | R, W, X: what translated code may do right now without the kernel. Same values as probe 1's TLB permission bits, so a TLB tag is the page address OR-ed with `pte & 7`. |
| 3 | CODE: blocks were translated from this page |
| 4–11 | kernel-only notes (dirty, came from the page cache) |
| 12–63 | host address of the frame |

Zero means not present. `PROT_NONE` pages have no entry; the `Vma` knows they exist. W is set only when a write needs no kernel work, so copy-on-write, dirty tracking and code-page protection are all the same event: a write fault on an entry without W inside a writable `Vma`.

The refill path in C:

```c
static uint64_t pt_lookup(const uint64_t *root, uint64_t va) {
    if (va >> 39) return 0;
    const uint64_t *l1 = load(&root[(va >> 30) & 511]); if (!l1) return 0;
    const uint64_t *l2 = load(&l1[(va >> 21) & 511]);   if (!l2) return 0;
    return load(&l2[(va >> 12) & 511]);
}
```

It takes no lock. That is sound because entries and tables are only *added* while other tasks of the mm hold a lease (one aligned 64-bit store each), and anything that removes or weakens an entry first revokes those leases (§3). Before filling a TLB entry the helper checks that the frame address lies inside the pool (P1).

The TLB stays as in probe 1: 256 entries of `{tag, addend}` per task, index from the page number XOR its next 8 bits. Its base register is dropped: the TLB sits inside `XlCpu` within `LDP` offset range of the `Cpu` pointer, which frees one host register (§5).

### Faults

`XL_FAULT(addr, access)` arrives in Rust, which takes the kernel lock and decides from the `Vma`:

| Situation | Action |
| --- | --- |
| no `Vma`, or `prot` forbids the access | `SIGSEGV` (`SEGV_MAPERR` / `SEGV_ACCERR`) at the faulting pc |
| just below a `grows_down` mapping and within the stack limit | extend the mapping, then as below |
| anonymous, no entry | allocate a zero frame, set R/W/X from `prot` |
| private file, no entry | take the snapshot frame for `(device, inode, revision, offset)`, filling it from the file if absent; map without W |
| shared regular file, no entry | take the live frame (snapshot on HostFs); first touch of a page beyond EOF is `SIGBUS` (`BUS_ADRERR`) |
| write, entry without W, frame reference count 1 and not in the page cache | set W |
| write, entry without W, frame shared | allocate, copy 4 KiB, point the entry at the copy with W, drop one reference |
| write, entry has CODE | flush the mm's code cache, clear CODE, then one of the two rows above |
| shared file mapping, write | allowed on TmpFs from `O_RDWR`; update the object frame, no COW |
| shared file mapping, execute | not permitted; `mmap` and `mprotect` cannot grant X |

### The operations

- `mmap` of a free range adds a `Vma` and no entries. No TLB work: an unmapped page has no TLB entry anywhere.
- `munmap`, `mprotect` that removes a permission, `MAP_FIXED` over an existing mapping, `mremap` that moves, `madvise(MADV_DONTNEED)`: revoke sibling leases, edit `Vma`s and entries, flush the affected range in every task's TLB, flush the code cache if any entry had CODE. `mremap` moves entries; frames are not copied.
- `mprotect` that only adds permissions edits the `Vma` and leaves entries alone; the next access faults and upgrades.
- `brk` grows or shrinks one anonymous `Vma`.
- **fork**: copy the `Vma` map; walk the parent's present entries; for a private mapping clear W in the parent's entry and write the same entry into the child's table, incrementing the frame's count; for a shared mapping copy the entry unchanged. Flush the parent's TLB. Cost is proportional to pages present, not to mapped size.
- **exec**: build a new mm, switch the task to it, drop the old one (decrement every frame, free the tables and the code cache).
- **Kernel access to guest memory** (`copy_in`, `copy_out`, strings, iovecs) walks the page table page by page under the kernel lock and calls the same fault code. It returns `EFAULT` where translated code would get `SIGSEGV` or `SIGBUS`. It uses raw-pointer copies only and never forms a Rust reference to guest memory, because sibling tasks may be writing it.

### Files in memory

There are two caches. See [live file pages](page-cache.md) for the Step 8 design and its limits.

- Private file mappings and ELF segments share read-only snapshot frames keyed by device, inode, revision and page offset. A private write copies the frame. Descriptor writes do not update the snapshot frames.
- Read-only shared StoreFs mappings share live frames keyed by device, inode and page offset. The object and journal are still authoritative: descriptor writes publish into resident frames after updating the object and metadata. A live mapping pins its inode through unlink. TmpFs maps its own object frames and allows W from `O_RDWR`, so descriptor I/O and mapped stores see the same bytes. Neither backend writes pages back.
- Shrinking clears mapped pages in place; it removes no PTEs and does not stop another address space. A first fault on a page wholly beyond EOF raises `SIGBUS`, even if a peer has that page mapped. Cache reclaim skips mapped frames.
- Read-only shared HostFs mappings use the lazy snapshot cache. Host-side edits may show on a later page fill, but do not update an existing frame. There is no whole-file snapshot at `mmap` time.

### Code and writes to code

Translated blocks belong to an mm's `XlCache`. When the translator reads from a page it sets CODE in the entry (an atomic OR; the only write the translator makes to kernel data). If the entry also has W, which means the guest mapped the page writable and executable, the translator returns `XL_CODE_WRITABLE` and Rust clears W first. From then on a write to that page faults (see the table), and unmapping or remapping it flushes the cache. The first implementation flushed the whole cache of the mm on any such event. Since 2026-11-21 the blocks of the affected guest pages are retired and the rest of the cache stays ([code-invalidation.md](code-invalidation.md)); the whole cache is still flushed when it is full, when it holds too much retired code, and at the first such event after a fork.

A store never completes inside a block of the page it writes. It faults; the page's blocks are retired and the write is enabled; the task then runs that one instruction from an unpublished translation, and what follows is translated from the new bytes (`xl_cpu_step`, code-invalidation.md U4). This paragraph used to say that such a block keeps running its old instructions until its end. That was wrong: before the fix the store faulted again after every retranslation and never completed.

From step 4 a cache is shared with a forked child until either side changes an executable mapping, and a cache is kept per executable image across `execve`. P5 makes the second possible: the same file is always mapped at the same guest address, and translated code contains guest addresses but no pointer to per-process host state.

Sizes, from Appendix A: probe 1 emits about 9 host words per guest instruction at stage 4 (*measured* over busybox and musl, each instruction translated alone, cold paths and exit stubs included). busybox's 174,450 instructions would become about 6.4 MiB if all were translated. The arena limit is 32 MiB per mm, reserved not committed, and one arena stays within the ±128 MiB reach of a direct branch.

### Step 2 uses less

Only single-threaded processes exist, so no lease is ever revoked. The loader reads segments into anonymous frames (busybox plus musl is 1.6 MiB per exec); there is no page cache and no guest file mapping. `execve` of busybox in the real trace maps no file from user space at all, because musl is both the interpreter and the only library. A forked child starts with an empty code cache.

### Rejected

- **Guest address = host address + constant, host MMU enforces protection.** No software TLB cost, but every guest process needs its own large contiguous host range in a 39-bit space shared with ART; `fork` needs a second copy of the address space with no host `fork`; 4 KiB `mprotect` and `mmap` semantics cannot be kept on a 16 KiB host; and faults arrive as host `SIGSEGV`, which means a handler inside ART's process. Probe 1 was built to avoid this and came in under its limit.
- **One host `mmap` per guest mapping** (what probe 1 does). Partial unmaps at 4 KiB break on 16 KiB hosts, copy-on-write needs copying or aliasing whole regions, the host's mapping count limit is shared with the app, and a guest `munmap` racing another guest thread becomes a host crash.
- **Host `mmap` of store files into guest pages.** Zero copy, but a guest that truncates a mapped file makes the host raise `SIGBUS` in pi's process, and the lifetime of each host mapping must be tracked against every TLB entry. The page cache costs one copy per page and removes both problems.
- **Guest page size equal to the host's.** Alpine's binaries are linked for 64 KiB alignment and would load, but guest behaviour would then differ between the S24 (4 KiB) and the Mac or a 16 KiB phone, and differential tests would diverge for reasons unrelated to bugs.

**Unsure.** Whether 1 GiB is the right default (Python plus git should need 100–300 MiB; not measured). Whether lowest-first allocation returns enough memory on 16 KiB hosts. Fork cost for a large process: a Python process with 50 MiB resident has about 12,800 entries to copy.

## 3. Processes and threads

**Decision.** One host thread per task. One mutex, the *kernel lock*, guards every piece of kernel state of an instance. Translated code runs outside the lock. System-call handlers never block; they return "wait for X" and the task's loop waits and retries.

### State

```rust
pub struct Instance { k: Mutex<Kernel>, cfg: Config }
pub struct Kernel {            // reachable only through the guard
    tasks: Slab<Task>, procs: Slab<Process>, mms: Slab<Mm>, fdtabs: Slab<FdTable>,
    frames: FramePool, pcache: PageCache, vfs: Vfs, futexes: FutexTable, timers: TimerHeap,
    next_pid: u32, failed: Option<String>,
}
struct Task {
    tid: u32, proc: ProcId, mm: MmId, cpu: Box<XlCpu>,
    sigmask: u64, pending: SigQueue, altstack: AltStack,
    wake: Arc<Waker>,          // one Condvar and one host wake descriptor
    lease: bool, dying: bool, clear_child_tid: u64,
}
struct Process {
    pid: u32, ppid: u32, pgid: u32, sid: u32, threads: Vec<TaskId>,
    fds: FdTabId, cwd: InodeRef, umask: u16, sighand: [SigAction; 64], pending: SigQueue,
    children: Vec<ProcId>, zombie: Option<i32>, creds: Creds, rlimits: Rlimits, exe: InodeRef,
}
```

Objects refer to each other by slab index, not by `Arc<Mutex<…>>`. There is no second lock to order against the first, and a function that takes `&mut Kernel` cannot be called without holding it.

### The loop of a task

```rust
loop {
    let ev = unsafe { xl_run(cpu) };                 // lease held, kernel lock not held
    let mut k = inst.k.lock();
    k.lease_drop(t);
    match ev {
        XL_SYSCALL => loop {
            match k.syscall(t) {                     // pure state transition
                Sys::Ret(v) => { k.set_x0(t, v); break }
                Sys::Block(w) => { k = wait(k, t, w); if k.signal_ready(t) { k.interrupt(t); break } }
                Sys::Gone => break,                  // exit, exec, sigreturn replaced the state
            }
        },
        XL_FAULT => k.fault(t),
        XL_UNDEF => k.post_sync(t, SIGILL), XL_BRK => k.post_sync(t, SIGTRAP),
        XL_POLL => {}, XL_CODE_WRITABLE => k.protect_code(t), XL_CACHE_FULL => k.flush_code(t),
    }
    if k.deliver_signals(t) == Dead { break }
    k.lease_take(t);                                 // waits on the Condvar while mm.stop is set
}
```

`wait` either waits on the task's `Condvar` (which releases the kernel lock) or, for a host descriptor that is not ready, releases the lock and calls `poll` on that descriptor and the task's wake descriptor. Pipes, `wait4`, futexes, sleeps and locks are our own queues and use the `Condvar`. Host sockets and the stdio descriptors pi passed in are non-blocking and use `poll`. A handler that blocked runs again from the start, so handlers commit nothing before they know they can finish.

### Run leases

A task holds its mm's lease from just before `xl_run` until just after it returns. Taking and dropping happen under the kernel lock. A task that must remove or weaken mappings of an mm with other tasks does this:

1. set `mm.stop`; call `xl_kick` on every other task that holds a lease;
2. wait on its `Condvar` until `mm.leases` counts only itself (tasks blocked in the kernel hold no lease and are not waited for);
3. change mappings and entries, flush the TLB range in every task of the mm with `xl_tlb_flush_range` (legal: none of them is in translated code), flush the code cache if needed;
4. clear `mm.stop`, wake the waiters.

The invariant that makes the lock-free refill of §2 sound: **a TLB is read only by its owner while it holds the lease, and entries are removed or weakened only while no other lease exists.** A process with one thread never waits. Processes do not share an mm, so two busybox processes in a pipeline run on two cores and never revoke each other. The same revocation is used by fork (the parent's siblings must not write while entries lose W), exec and `exit_group` (the siblings die), a code-cache flush, and a copy-on-write break in a multi-threaded mm (a sibling may hold a read-only TLB entry for the old frame and would otherwise read stale data).

### Code arenas and threads

Added 2026-11-20 for step 5. It answers the question at the top of [step5-results.md](step5-results.md) and changes no code. Numbers marked *measured today* are explained at the end of this section; estimates are labelled.

**Decision.** One code arena per mm, shared by all of its tasks and executed by them at the same time.

- Between flushes an arena only grows. A task that needs a missing block takes the arena's *translator mutex*, writes the block into unused space through the writable view, and publishes it. Running tasks are not stopped and take no lock.
- The only published word that is ever rewritten is the unconditional `B` of an edge that was not linked yet. It is replaced by another `B` with one aligned 32-bit store.
- Everything that is not growth (a flush, leaving an arena shared with a fork sibling, freeing) happens under the mm stop of "Run leases", when no task of that mm is inside.
- Every arena has two views of one memory object, one writable and one executable. No arena page ever changes protection.

This is option (b) of the question with the exclusive mode made narrow: translators exclude each other, a flush excludes everyone, a translator excludes no runner. It is what §8 step 2.0 planned for the case that both views can be mapped, and they can: S24 and 16 KiB emulator, in the app process and in `:linux` (*measured*, step 3).

**Why a runner needs no lock.** Every state a runner can observe is a correct program, and states only move down this table:

| A runner sees | What it does |
| --- | --- |
| the block is not in the table, or its entry is not published yet | waits for the mutex, looks again, finds the block or translates it |
| an edge that still points at its exit stub | leaves to the dispatcher, finds the block in the table, enters it |
| the edge patched | branches straight to the block |

- The stub of an edge is never removed before a flush, so the old `B` stays correct. A core that sees the new word late, or never, loses time and nothing else.
- Old and new are both `B`. The Arm architecture lists `B` among the few instructions that may be rewritten while another core executes them, with the guarantee that the old or the new instruction runs (Arm ARM, "Concurrent modification and execution of instructions"; both the old and the new instruction must be on the list). Whether conditional branches are on it depends on the manual's revision. This design needs only `B`.
- The translator already keeps to this. `xlat/emit.c` links a conditional branch only while its own block is being emitted, or sends it through a `B` of its own; the patch loop in `xlat/cache.c` writes only those `B` words. From now on that is a rule, not a habit.

**Rules for `xlat/`.**

1. Order under the mutex: look again; read the guest code and mark its page CODE; emit; synchronise the instruction cache for the new words in both views; publish the table entry; patch the waiting edges and synchronise each. Nothing refers to a block before its last word is written and synchronised. Today `code_plus1` is set before emission starts; it becomes the last store.
2. The block table is insert-only between flushes. Key and code position are separate atomic stores, key first; a key without a position is a miss. The dispatcher's lookup only reads. Inserting the placeholder for a missing pc, which the lookup does today, moves under the mutex.
3. `xl_enter` executes `ISB` before it branches into the arena when its task has not yet synchronised with the arena's current publication generation. The dispatcher reads the generation with acquire order after finding the published position. An in-progress publication forces `ISB` without recording a generation. A flush or rebind invalidates the task's recorded generation. See [design notes](design-notes.md#step-5) for the migration and branch-patch arguments.
4. The mutex is a leaf lock: taken only inside `xl_run`, never held when `xl_run` returns, and its holder makes no system call (with two views there is no `mprotect`). It is held for one block.
5. `xl_cache_flush`, snapshot, reuse and free keep today's contract: no task is inside. Register profiling stays a single-task tool; its counters are not atomic. The fault guard covers the whole reservation instead of the words up to `end`, which now moves under a runner.
6. Two views are the only mode. Android uses the `memfd` views of step 3. Darwin needs an alias made with `mach_vm_remap`: POSIX shared memory maps there with `PROT_EXEC` but faults when executed (*measured today*). The RW→RX path and `PL_CACHE_DUAL` are deleted once both hosts pass; a host that refuses the second view fails `pl_open` with its errno. I do not want a second concurrency model that only untested devices run.

**Rules for the kernel.**

- The arena belongs to the mm (`Mm.cache`, as §2 already says), not to the task. Thread `clone` adds a task to the mm and so to its arena. A `vfork` child is a task of the parent's mm until it execs, also when the parent has other threads.
- Step 4's arena lease (one runner per arena, FIFO hand-off, 200 µs quantum) is deleted, for fork siblings too. Tasks of different mms that share an arena after fork run at the same time. The translator mutex is the only arena lock and it lives in C.
- A flush in place needs two things: this mm is the only one bound to the arena, and it is stopped with its leases drained. Then nobody is inside and the mutex is free.
- If a fork sibling's mm is bound too, the mm that changed *detaches* instead, as in step 4: under its own stop, every one of its tasks is bound to a fresh arena before any re-enters. The sibling keeps running in the old one. Step 4's conservative trigger stays (`code_shared`: any write fault or mapping change in an executable mapping).
- `XL_CACHE_FULL` is a flush or a detach by the same two rules. In a threaded mm it is therefore a stop.
- One protocol, one order: the kernel lock, then the stop of "Run leases". The arena adds one line to step 3 of that protocol, which already says "flush the code cache if needed". A stop waits for a task that is queued on the translator mutex; that wait is bounded by the blocks queued ahead of it, microseconds each.
- **The CODE bit needs a fix with any arena model.** `xl_code_page` sets CODE with a blind store, and the fault path sets W on the same entry. With two tasks in one mm the two can cross: W is set, CODE is lost, and the page is then written with translations of its old content still live. Both stores become compare-and-swap against the value their side examined; the loser reads again and decides again. If CODE won, the writer takes the flush row of §2's fault table. If W won, the translator returns `XL_CODE_WRITABLE`.

**The options, weighed.** (a) is one arena per task. (b-strict) is one arena with every sibling stopped for each translation, patch and flush. The thread counts are a guess at the goal's worst ordinary case: 8 Python pool workers (CPython's default pool at `cpus` = 4), 4 git pack threads, one short resolver thread per curl lookup if Alpine's curl is built that way (not checked). The goal traces of Appendix A create one thread in total (*measured*).

| | (a) arena per task | (b-strict) shared, stop to mutate | Chosen |
| --- | --- | --- | --- |
| New concurrency inside the arena | none | none | readers race one writer; correctness rests on the order in rule 1 |
| First script of step5-results.md asserts | B writes only to its own arena | B is not admitted until A has left | B is admitted while A runs and writes one `B` word on A's page |
| What a bug looks like | one of N arenas missed by a flush; otherwise slow or large, visible in a report | a stalled or livelocked mm | a rare wrong jump in the host process: the worst kind, contained only by `:linux` |
| New machinery outside the arena | arena lifetime per task, flush of N arenas per mm event, a memory budget, a rule for which arena an image keeps | the stop protocol on the translation path | none; the step-4 arena lease is removed |
| Code memory for 8 more threads | 8 × (1.75 MiB table + 1–3 MiB code) = 22–38 MiB (estimate) | 0 | 0 |
| Start of a thread | new arena, and it translates everything it runs: about 1–2 ms on the Mac for 784 blocks, 13–60 ms on the S24 for a Python worker (estimate) | 0 | 0 |
| Translating 9,792 blocks with 3 siblings running | 13 ms at the Mac's rate, in each thread that needs them | 13 ms, plus 9,792 × 3 stops at 5–20 µs = 0.15–0.6 s of stalled siblings (estimate) | 13 ms once; siblings keep running |
| Flush after a write to code or `munmap` of code | under the stop, N arenas | under the stop | under the stop |
| Needs two views | no | no | yes |

Where the numbers come from:

- **Size.** `sizeof(XlCache)` is 1,835,360 bytes without the code (*measured today*); the hashed table is touched all over after a few hundred blocks. Code is 191–222 bytes per block (*measured today*): `busybox true` 784 blocks and 0.16 MiB, `apk info` 9,792 blocks and 1.94 MiB. A Python worker's own code is not measured; I assume 5,000–15,000 blocks.
- **Against the pool rule.** Code arenas are host memory outside `ram_bytes`, so the cap of [decisions.md](decisions.md) does not see them. The 22–38 MiB of (a) is 9–15% on top of the smallest pool (256 MiB) and 2.5–4% on top of the S24's 889 MiB. Worse than the amount is that it grows with the thread count, up to `max_tasks`. With one arena per mm, threads add nothing; processes still do, as today.
- **Translation.** 1.1–1.3 µs per block on the Mac, and as much again for the two protection changes around it (*measured today*; the Mac is not the phone, I assume 2–3× for the S24). The second half disappears with two views. Step 4's suite spent 10.85 s of 182.90 s there (*measured*, step 4); if all of it goes the suite is at about 5.25× instead of 5.58× (estimate).
- **A stop.** Kick, reach a safe point, save 63 registers, take the kernel lock, wake a condition variable, and the same back. 5–20 µs per sibling is my estimate; nothing measures it yet. Step 5's report will.

How the choice meets the rest:

- **Fork sharing.** Unchanged in what is shared and when it ends; changed in that siblings no longer take turns. A pipeline's stages run in parallel inside one arena. Step 4 measured 2.44 s of 182.90 s in lease bookkeeping and did not measure the serialisation itself.
- **Image reuse.** Unchanged: an arena whose last mm is gone is kept under its image key and validated on reuse. It now holds what every thread translated. Under (a) only one thread's arena could be kept, and each new `python3` would translate its workers' code again.
- **Revocation.** `munmap`, `mprotect` and writes to code keep the one protocol of "Run leases". There is no second lease whose order against the first must be defined, which was the cost of the shared path as [step5-results.md](step5-results.md) described it.
- **The later performance step.** Sharing one TLB check across accesses changes what a block contains; the TLB stays per task and the block stays immutable once published, so the two do not meet. The constraint this section adds for later work: published code changes only by a `B` word, by publishing a new block and redirecting to it, or under the stop. Per-page invalidation fits the third. If the mutex shows up when many threads warm up at once, each translator can emit into its own chunk and take the mutex only to publish; the runner's side does not change.

**Tests, in the order they are built.**

1. *Before any kernel work*, in `xlat/` on the Mac, the S24 and the 16 KiB emulator (app process and `:linux`):
   - the second view on Darwin;
   - a patch stress: one thread runs through an edge while another rewrites its `B` between two valid targets through the writable view. Every pass must reach one of the two, both must be seen, nothing else may happen;
   - a pause hook at five points of translation (first word emitted, last word emitted, synchronised, published, edge patched). At each, a second thread looks the pc up and runs the source block: a miss until "published", the stub until "edge patched", the same guest state every time. A third thread that misses on the same pc waits and then finds one block, not two.
   - This replaces the first script proposed in step5-results.md. Its assertion becomes: B *is* admitted as translator while A runs; B's only store below the old end of the arena is one `B` word; no arena page changes protection; a second translator waits for B.
2. *Fork siblings without the arena lease*: `make check`, the shared-cache fork fixture and BusyBox suite parity. This puts the arena protocol under every `a | b` of the step-4 corpus before any mm is shared.
3. *T3*, with scripted leases: the second script of step5-results.md as proposed (two runners and one task in a futex wait, then `munmap`: no new lease after the stop, no frame freed after only the first runner left, no wait for the parked task, all three TLBs and the arena flushed before anyone re-enters). Added: a flush in place is refused while a fork sibling is bound; a detach rebinds every task of the mm before any re-enters; CODE against W in both orders; a `vfork` child of a threaded parent.
4. *T2 and the step's exit test*: threads that keep translating new code with edges into pages their siblings execute, while one thread writes to and unmaps code. The translator's C runs under the thread sanitizer on the Mac; generated code is not instrumented.

**Rejected.**

- **(a) One arena per task.** The smallest change to `xlat/`, and my fallback. Rejected as the design because the mm stop, the TLB flushes and the CODE fix are needed anyway, so what (a) avoids is only rules 1–3, and it pays for that on every thread start and in memory that the pool cap does not bound.
- **(b-strict) Stop siblings for every mutation.** No lock-free reader. Rejected: it puts the most expensive operation of §3 on the path of every new block, and step 2.0 was run precisely so that this would not be needed.
- **(c) A frozen shared arena plus a private arena per task for new blocks.** Nothing published is ever written. Rejected: an edge out of the frozen part can never be linked, most of a worker's code is first reached after `clone` and is duplicated as in (a), and it adds a second table to every lookup.
- **(c) No patching: every late edge goes through a table slot.** Published code becomes fully immutable. Rejected: a block's forward edges are almost always translated after it, so most hot edges would cost a load and an indirect branch for good, with generated code already the largest share of time (step 4). The architecture permits the one patch we need.

**What would change this.** The patch stress fails on a CPU pi supports, or a supported Android version refuses the executable view. Then (a), with the same kernel rules; the difference is who owns the arena.

**Unsure.**

- A task that reaches fresh code through a patched edge has executed no `ISB` since that code was written. The code was synchronised before the edge was patched, and that is the order the architecture asks of the writer; the implementer should read the Arm ARM section again against rule 1. If the stress ever shows a stale instruction: `membarrier` with `MEMBARRIER_CMD_PRIVATE_EXPEDITED_SYNC_CORE` at each flush where the app's seccomp filter allows it, or a fresh mapping per flush.
- The block table reports `XL_CACHE_FULL` at 12,288 slots, placeholders for untranslated targets included, and `apk info` already translates 9,792 blocks (*measured today*). Python will overflow it, and in a threaded mm every overflow is a stop of the mm plus translating everything again. The table must grow before step 7 under any option.
- Code memory has no instance-wide limit. Whether it needs one, and how large, is a rule like the pool's and is the user's.
- Whether `memfd` views are allowed on Android versions older than the two tested, and whether macOS keeps allowing the alias. The second affects only the test host.

**Measured today** (Mac, Apple M4, `build/pilinux-mac` at `1b9be30`, a copy of the step-4 installed store; scratch files in `/tmp/pi-linux-arena-work`, not in the repository). Blocks and bytes are from `--stats`; times are sums over 30 runs of the 1 ms wall sampler (`PL_WALL_PROFILE`), about 25 samples of translation for `true` and 390 for `apk info`, so they are coarse.

| Command | Blocks | Host code bytes | Translation, µs per block | Protection changes, µs per block |
| --- | ---: | ---: | ---: | ---: |
| `busybox true` | 784 | 168,376 | 1.08 | 1.41 |
| `busybox ls /` | 1,634 | 362,832 | — | — |
| `apk --version` | 6,536 | 1,250,536 | — | — |
| `apk info` | 9,792 | 2,037,472 | 1.34 | 1.27 |

A short C probe mapped 1 MiB twice and ran the patch stress of test 1 for 20 s: 1.40 × 10¹⁰ passes through the edge during 7.5 × 10⁷ rewrites, every pass reached one of the two targets, both were seen. The alias made with `mach_vm_remap` and then set read-execute worked. A POSIX shared memory object mapped twice was accepted with `PROT_EXEC`, read back correctly, and raised `SIGBUS` on the first call. This is one CPU, one host and one pair of threads; it is why the test is first, not a substitute for it.

### Safe points

`xl_kick` stores 1 into `cpu->poll`. Translated code reads that byte, with a scratch register and without touching NZCV, in two places: before every direct branch whose target is not after it, and in every indirect branch sequence. Any cycle of guest execution contains a backward direct branch or an indirect branch, so a kicked task leaves within one loop iteration. The dispatcher also checks the byte before entering a block. At these points all mapped registers are saved by the exit stub and the spilled ones are already in `XlCpu`, so the state is precise. Cost: two instructions per loop iteration and per call or return; I estimate 1–5% on tight loops and it must be measured on `bench/` before it is accepted (§8, step 2b).

### fork, vfork, clone, exec, exit, wait

- **fork** (`clone` with only an exit signal; all 20 forks in the goal traces look like this, *measured*): new `Process`, new mm by the copy of §2, copy of the descriptor table (the open files themselves are shared), copy of signal dispositions, cwd and umask; new `Task` whose `XlCpu` is a copy with `x0 = 0`; a new host thread running the loop. Host threads get 512 KiB stacks. The phantom process killer never sees anything: there is one host process.
- **vfork** (`CLONE_VM|CLONE_VFORK`; Python's `subprocess` uses it through `posix_spawn`, *measured*): a new process whose task shares the parent's mm. The parent waits in the kernel until the child execs or exits. No page-table copy.
- **threads** (`CLONE_VM|CLONE_THREAD|CLONE_SIGHAND|CLONE_FILES|CLONE_SETTLS|…`): a new task in the same process and mm; `tpidr` set from the `tls` argument; parent and child tid pointers written; `CLONE_CHILD_CLEARTID` clears the word and wakes its futex at exit. Other flag combinations return `EINVAL` until something needs them.
- **execve**: resolve the path; a file starting with `#!` re-runs with its interpreter; read the ELF headers and the `PT_INTERP` image; revoke leases and end sibling threads; build a new mm; close close-on-exec descriptors; reset caught signals to default; write argv, envp and the auxiliary vector (`AT_PHDR`, `AT_PHENT`, `AT_PHNUM`, `AT_PAGESZ`, `AT_BASE`, `AT_ENTRY`, `AT_UID`…`AT_EGID`, `AT_HWCAP`, `AT_HWCAP2`, `AT_CLKTCK`, `AT_RANDOM`, `AT_SECURE = 0`, `AT_EXECFN`, `AT_PLATFORM`; no `AT_SYSINFO_EHDR`, so musl makes real system calls for time); bind the `XlCpu` to the new mm. The host thread and the pid stay.
- **exit**: a task leaves its loop and its host thread ends. `exit_group` marks every task of the process dying and kicks or wakes it. The last task turns the process into a zombie with its status, hands its children to a reaper inside the kernel that collects them at once, posts `SIGCHLD` to the parent and wakes it.
- **wait4 / waitid**: scan the children for a zombie; otherwise block on the process's child queue.
- **Sessions and groups**: the ids are stored and `kill` to a group works. There is no controlling terminal and no job control; stdio is whatever pi passed, and `isatty` is false.

### Signals

- State: 64 dispositions per process, a pending queue per process and per task, a mask and an alternate stack per task.
- **Synchronous** signals come from exits with a precise pc: `XL_FAULT` → `SIGSEGV`, `XL_UNDEF` → `SIGILL`, `XL_BRK` → `SIGTRAP`.
- **Asynchronous** signals (`kill`, `tgkill`, `SIGCHLD`, `SIGPIPE`, timers): queue the signal, pick a task that does not block it, set its wake flag, `xl_kick` it and notify its `Condvar` or wake descriptor. It is delivered when that task next passes the bottom of its loop.
- **Delivery to a handler**: write the frame the Linux aarch64 ABI defines onto the guest stack or the alternate stack (`siginfo`, `ucontext` with the 31 registers, sp, pc, pstate, the FP/SIMD record, the old mask); set `x0` = number, `x1`, `x2` = pointers, `x30` = the handler's `sa_restorer` or our trampoline page, `pc` = handler; apply `sa_mask`. `rt_sigreturn` reads the frame back. The exclusive monitor record (§5) is cleared.
- **A blocked system call** that is interrupted has committed nothing. It returns `EINTR`, or with `SA_RESTART` the pc is moved back 4 so the `SVC` runs again after the handler.
- **Default actions**: terminate (status carries the signal; no core file), ignore, stop and continue (a stopped task waits at the bottom of its loop).
- musl's internal signals 32–34 need nothing special.

### Futex and time

`FUTEX_WAIT`, `WAKE`, `REQUEUE`, `CMP_REQUEUE` and the `BITSET` forms. `FUTEX_PRIVATE_FLAG` always selects `(mm, address)`. Without the flag, private anonymous memory still uses `(mm, address)` so a fork followed by copy-on-write does not strand waiters. Anonymous `MAP_SHARED` has a shared backing object that survives fork; waiters use `(frame, offset)` and retain the frame for the lifetime of the wait. The value is read and the task queued under the kernel lock; the waker changes the value in translated code with a real host atomic operation and then calls `FUTEX_WAKE`, which takes the same lock, so no wake is lost. Robust lists and priority inheritance return `ENOSYS`. Timeouts use `Condvar::wait_timeout`. One timer thread per instance serves `alarm`, interval timers and `timerfd`.

### Step 2 uses less

`busybox sh -c 'echo hi | cat'` on real Linux (*measured*, Appendix A) needs fork twice, one `execve`, a pipe, `wait4`, and one `SIGCHLD` handler run with `rt_sigreturn`. So step 2 includes fork, exec, wait, pipes and the delivery of one asynchronous signal, but no threads, no revocation, no futex, no timers.

### Rejected

- **All tasks on one host thread** with our own scheduler. No revocation, no data races, deterministic. Rejected because every blocking host call would need a non-blocking form and an event loop, a pipeline would use one of eight cores, and the kernel lock already gives the kernel the same single-threaded simplicity while user code runs in parallel.
- **Fine-grained locks.** More parallel system calls. Rejected until a measurement shows the kernel lock is the bottleneck; guest time is mostly spent in translated code.
- **Host signals to interrupt tasks** (`pthread_kill` plus a handler). The handler would run at an arbitrary host instruction, not at a guest instruction boundary, and it would put a handler into pi's process (P2).
- **Invalidating other tasks' TLB entries without stopping them** (a sequence counter and a grace period). It avoids the wait in step 2 of the lease protocol. I keep it as the upgrade if multi-threaded programs spend visible time in revocation; it is harder to get right and nothing needs it yet.

**Unsure.** The cost of revocation for programs with many threads that map and unmap often (Python with threads, git's threaded pack code). Host thread creation per fork (not measured; a pool of parked threads is the remedy). Holding the kernel lock during large store reads; the remedy is to pin the frames and release the lock around the host call.

## 4. The file system

**Decision.** Guest files live in an object store in the app's private directory: contents as plain host files named by inode number, everything else (names, directories, modes, owners, times, link counts, symlink targets, device numbers) in a table we own, held in memory and made durable by an append-only journal. Other trees are mounted beside it behind one VFS interface.

### Why the host tree cannot be the guest tree

What `apk add python3 git curl` actually does (*measured*, Appendix A): 1,692 `fchownat`, 1,570 `renameat`, 1,566 `unlinkat`, 1,391 `utimensat`, 479 `symlinkat`, 126 `mkdirat`; git's smoke test calls `linkat` 6 times. The app can do none of chown, hard link or mknod in its storage, and the guest runs as uid 0 and expects root's access whatever the mode bits say. The Alpine tree itself is 335 symlinks against 83 regular files, most of them absolute (`/bin/ls -> /bin/busybox`), which the host would resolve against the host root. So the metadata of every file has to live in our hands anyway; once it does, keeping the names there too costs little and removes the remaining host differences (case-insensitive APFS on the Mac, forbidden names, link counts).

### Layout on the host

```
<store>/obj/3f/000000000001a23f     contents of regular file inode 0x1a23f (256 fan-out directories)
<store>/meta/snapshot               compact image of the table
<store>/meta/journal                records appended since the snapshot
<store>/lock                        one instance per store
```

```rust
struct Inode { ino: u64, kind: Kind, mode: u16, uid: u32, gid: u32, nlink: u32,
               size: u64, atime: Ts, mtime: Ts, ctime: Ts, opens: u32 }
enum Kind { File, Dir(BTreeMap<Box<[u8]>, u64>), Symlink(Box<[u8]>), Fifo, Sock, Chr(u32), Blk(u32) }
```

- The whole table is in memory. A lookup, `stat` or `readdir` makes no host call. Estimate: about 150 bytes per inode; the final system of §8 has 2,273 inodes (*measured*), a large Python environment perhaps 100,000, which is 15 MiB. If that becomes a problem, cold directories move out of memory; the on-disk format does not change.
- Journal records: create, link, unlink, rename, set-attributes, symlink, set-size, orphan. Each carries a length and a CRC. A record is written with one `write` before the system call returns.
- Durability. Android may kill the app at any instruction. Replay stops at the first record whose length or CRC is wrong and truncates there. Names, renames, links, modes, owners, times and sizes follow the last complete record. File bytes are not journaled; interrupted in-place writes and truncates may tear. A replacement written to a temporary file and fsynced before a rename must recover as either the old or the new file, not a mixture.
- Order for a new file: create the object file, then append the create record. An object without an inode is garbage and is removed at mount; a missing object for a live inode is reported.
- Extension (including append): write or extend the object first, then append the size record. Shrinking truncate: append the new size first, then shrink the object. On replay, trim bytes beyond the journaled size; zero-extend a shorter object and report it as torn, not as an `fsck` error.
- Guest `fsync`, `fdatasync` and `sync` flush the affected object data and any required directory entries before the journal. Periodic sync (about once a second) limits power-loss exposure. A process kill does not itself discard the host's dirty data.
- Unlinked but open: the inode becomes an orphan and retains its object through the last close. Do not reclaim the object while journal rollback could still refer to it. Replay removes durable orphans and unreferenced objects.
- Snapshot when the journal passes 8 MiB and at `pl_close`: sync the live contents and journal, write and `fsync` a new snapshot, rename over the old one, sync the metadata directory, then truncate the journal. The snapshot records the last included record number so replay can skip that prefix if a kill occurs before truncation.
- Hard links, chown, mknod, FIFOs, set-uid bits, any byte string as a name, case sensitivity: table operations, identical on every host.

### VFS

```rust
trait Fs { fn root(&self) -> NodeId; fn statfs(&self) -> StatFs;
    fn lookup(&mut self, dir: NodeId, name: &[u8]) -> Result<NodeId>;
    fn getattr(&self, n: NodeId) -> Result<Attr>;  fn setattr(&mut self, n: NodeId, a: SetAttr) -> Result<()>;
    fn create(&mut self, dir: NodeId, name: &[u8], kind: NewKind, mode: u16) -> Result<NodeId>;
    fn link(..); fn unlink(..); fn rename(..); fn readlink(..); fn readdir(.., cookie: u64, ..);
    fn open(&mut self, n: NodeId, flags: u32) -> Result<Box<dyn FileOps>>; }
trait FileOps { fn read_at(..); fn write_at(..); fn set_len(..); fn fsync(..);
    fn poll(..) -> Ready; fn ioctl(..); fn host_fd(&self) -> Option<i32>; }
```

| Mounted at | Backend | Notes |
| --- | --- | --- |
| `/` | `StoreFs` | the object store |
| `/dev` | `DevFs` | `null`, `zero`, `full`, `random`, `urandom`, `tty`, `fd`, `stdin`/`stdout`/`stderr`, `shm` |
| `/proc` | `ProcFs` | what the traces touch first: `self`, `self/exe`, `self/fd/N` (openable and executable; apk runs package scripts from a `memfd` through this path, *measured*), `N/stat`, `self/maps`, `cpuinfo`, `meminfo`, a few `sys` entries |
| `/tmp`, `/run`, `/dev/shm`, `memfd_create` | `TmpFs` | contents in pool frames |
| any path pi asks for | `HostFs` | a host directory, see below |

- **Path walk** is ours, one component at a time, iterative: `.`/`..`, mount crossings, at most 40 symlinks, `AT_FDCWD` and directory descriptors, `O_NOFOLLOW`, `AT_SYMLINK_NOFOLLOW`, `AT_EMPTY_PATH`, trailing slashes. The host never follows a guest symlink.
- **Permissions.** The guest starts as uid 0. Credentials are stored and `setuid` works, but the first implementation grants every access, as root would get. Mode-bit checks for other uids are a small addition when something needs them; I do not know yet whether anything in the goal does.
- **Descriptors.** `FdTable` holds `(open file, close-on-exec)` per slot; an open file holds the `FileOps`, the offset and the status flags and is shared across `dup` and fork. Kinds besides store files: pipe (64 KiB ring), host descriptor, socket, eventfd, epoll, timerfd, memfd.
- **Locks.** `flock` and `fcntl` record locks are a table inside the kernel (apk takes `flock` on its database, *measured*).
- **Times** are kept with nanoseconds; access times are not journalled.

### HostFs

A pass-through of one host directory: names and contents are the host's, lookups use `openat` with `O_NOFOLLOW`, symlinks are read with `readlinkat` and resolved by our walker.

- **Step 2 uses it as `/`.** The reference run on the phone uses a minirootfs extracted under `/data/local/tmp`; mounting that same directory read-only means both runs see the same files. Ownership is reported as 0:0 and modes come from the host.
- **Afterwards** it is how pi exposes a host directory to a Bot, for example a workspace in app storage or a folder on shared storage, at a guest path such as `/mnt/host`. On shared storage there are no mode bits and no symlinks: modes are reported as 0644/0755, `chmod` and `chown` succeed without effect, `symlink` and `link` fail with `EPERM`. git on such a mount needs `core.filemode=false` and `core.symlinks=false`.
- It is not suitable as the root: no ownership, no hard links, and on the Mac the names fold case.

### How pi reads and writes guest files

Through `pl_file_*` (§7). These calls take the kernel lock and use the same VFS and walker as a guest system call, with root credentials and the guest root as `/`. They work whether or not a guest process is running, and they see exactly what the guest sees, including `TmpFs` and mounts. pi must not touch `<store>` directly; the host files there are not the guest's tree.

**First install.** pi writes `/bin/busybox`, `/lib/ld-musl-aarch64.so.1` and the minirootfs tarball through `pl_file_write`, then spawns `/bin/busybox tar -xzf` inside the guest. The guest's own tools unpack the system, which needs no tar or gzip code of ours and exercises the store on the first run. A native tar importer is an optimisation to add if this is slow (4 MiB compressed; not measured).

### Rejected

- **Host tree plus a side table for what the host cannot hold.** Files can be inspected with adb and pi could read them directly. Rejected: the side table ends up holding owner and mode for every file and all hard links, so pi could not safely bypass it anyway; absolute symlinks need our walker regardless; and behaviour differs between Android storage and APFS.
- **One image file with a block file system inside.** Self-contained, but we would write allocation, free-space handling and crash consistency for data, not only for metadata.
- **SQLite for the table.** Crash consistency for free. Rejected for the first version: it is a large dependency to bundle, and one transaction per metadata operation needs batching to keep up with about 8,000 file-system calls in a 4-second `apk add`. The journal is small and its format is ours to change. If the journal turns out to be a source of bugs, SQLite is the fallback and the `Fs` trait hides the difference.
- **A read-only base layer shipped in the APK with a writable layer on top.** Faster first start and an easy reset. Deferred: whiteouts and copy-up are extra code, and the first install above is simple.

**Unsure.** Journal correctness under a kill at every point (tested by injection, §6). Memory for very large trees. How apk reacts to our `statfs` numbers. Whether one host file per guest file is too slow for tens of thousands of small files on f2fs; small files could move into the journal later.

## 5. What the translator needs next

Probe 1's decoder already accepts 98.79% of busybox's instruction words, 87.86% of musl's, and 97.71% of the 5.09 M words in all 130 ELF files of the final system (*measured* by running the decoder over every word, Appendix A). The gaps are few classes, not a long list of single instructions.

| Class not yet decoded | busybox + musl | final system | Plan |
| --- | ---: | ---: | --- |
| FP/SIMD data processing (incl. crypto) | 6,814 | 44,255 | copy; rewrite general-register operands |
| FP/SIMD scalar and pair loads/stores | 4,466 | 34,963 | existing memory path with V registers |
| Integer data processing: `ccmp`/`ccmn`, `rev`/`clz`/`rbit`, widening multiplies, `umulh`/`smulh`, `adc`/`sbc`, CRC32 | 1,373 | 26,896 | copy with register rewrite |
| `brk` | 245 | 3,853 | exit `XL_BRK` |
| `mrs` / `msr` | 125 | 1,263 | rewrite, see below |
| `dmb`, `dsb`, `isb` | 126 | 195 | copy |
| AdvSIMD structure loads/stores (`ld1`…`st4`) | 0 | 1,522 | translate address, run on the host address |
| Exclusive, ordered, CAS | 240 | 1,067 | see below |
| `prfm` | 0 | 939 | drop (no-op) |
| LSE atomic memory operations | 0 | 56 | translate address, same instruction |
| PAC and BTI hints, `dc`/`ic` | 1 | 74 | see below |
| SVE/SME and other encodings behind a capability bit | 0 | about 1,360 | not advertised; `SIGILL` if reached |

Step 2 needs the rows with a non-zero count for busybox + musl. A variadic function such as `printf` saves q0–q7 in its prologue and musl's `memset` uses `dup` and `stp q`, so vector registers are needed for the first line of output.

### Decoder

One table follows the encoding groups of the Arm ARM. Each leaf gives the class and, for the fields Rd, Rn, Rm, Ra, Rt, Rt2, the role of each: general register (31 = ZR), general register (31 = SP), vector register, or not a register. Three translation strategies cover everything:

1. **copy**: no general-register field names a spilled register, nothing depends on pc or memory. The word is emitted unchanged.
2. **remap**: load spilled sources into scratch registers, emit the word with the fields replaced, store a spilled destination.
3. **rewrite**: memory access, pc-relative, branch, system. Class-specific code.

A word that matches no leaf is unknown (P3). `xl_classify` exposes the table to the census tool and the tests, so there is one definition of "supported".

### Registers

Usable host registers: x0–x30 without x18, so 30. The guest has 32 values (x0–x30 and SP). The translator needs the `Cpu` pointer and four scratch registers. That leaves 25 homes and 7 spilled guest registers. Probe 1 spills 9, among them x19, x20 and x30.

| Guest | Host |
| --- | --- |
| x0–x9, x16, x17, x19–x30 | the same host register (24 registers) |
| x10–x15, x18 | `Cpu.x[]` |
| SP | x11 |
| — | x10 = `Cpu` (the TLB is at a fixed offset from it), x12–x15 = scratch |

Share of instructions that name a spilled register (*measured*, static):

| Code | probe 1 map | this map |
| --- | ---: | ---: |
| busybox + musl | 32.45% | 1.58% |
| libpython 3.14 | 29.40% | 1.67% |
| git | 34.51% | 0.84% |
| libcrypto | 35.83% | 2.38% |

- Guest x30 lives in host x30, so `BL` and `RET` need no memory traffic. Helper calls pass their return address in a scratch register and the stubs save x30 themselves.
- The `Cpu` pointer and guest SP are now in caller-saved registers; the helper stubs save them with x0–x9.
- This is a static count. musl's `memcpy` is hand-written and uses x6–x14, and `bench/` is compiled with clang, which uses x9–x17 freely (the reason for probe 1's x15–x17 fix). The table is data in one place; step 2 adds `--regprof` (executions per block times registers named in it) and the map is revisited with those numbers. I expect memory-heavy code to be dominated by the TLB check either way.

### Memory instructions

- All addressing forms of the load/store group: unsigned offset, unscaled, pre- and post-index, register offset with extend, pairs, literal, no-allocate pairs (as ordinary pairs), unprivileged forms (as ordinary at EL0), each with general or vector registers. Sizes 1 to 16 bytes, pairs to 32; the cross-page bounce buffer grows from 16 to 64 bytes.
- AdvSIMD structure forms have only base or post-index addressing and touch up to 64 bytes: translate the first address, check the span stays in one page, run the same instruction with the base replaced by a scratch register holding the host address, then apply the post-index to the guest base. A span that crosses a page goes through the bounce buffer.
- Writeback with the base equal to a transfer register is unpredictable in the architecture; it becomes `SIGILL`.
- The next speed lever, after correctness: accesses off the same unmodified base in one block (a prologue storing six pairs) can share one TLB check when their offsets are known to span less than a page from the first. Not in step 2.

### Exclusives and atomics

- Between `LDXR` and `STXR` the translated code would perform TLB loads and may leave to the dispatcher, either of which can clear the host's exclusive monitor, so the pair cannot be copied. `LDXR`/`LDAXR` becomes an ordinary load that records address, size and value in `XlCpu`. `STXR`/`STLXR` checks the address and size, then compare-and-swaps the recorded value for the new one on the host address and writes 0 or 1 to the status register. The swap is an assembly stub: `CASAL` when the host has LSE (the S24 and the Mac do, *measured*), otherwise a host `LDAXR`/`STLXR` loop with nothing in between.
- Weaker than the architecture in one way: a value changed and changed back is not noticed. musl's atomics and compiler-generated atomics express compare-and-swap, for which this is exact. A program that depends on the stronger property would misbehave; I know of none in the goal.
- `LDAR`/`STLR`, LSE operations and `CAS` take a base register only: translate the address and run the same instruction. LSE is advertised only if the host has it.
- Ordinary loads and stores are host loads and stores on the same memory, so the guest sees the host's own memory ordering, and `DMB` is copied.
- 128-bit exclusive pairs are not in the census; `SIGILL` until needed.

### System registers and hints

| Guest instruction | Translation |
| --- | --- |
| `mrs x, TPIDR_EL0` (1,102 sites) / `msr` | load from / store to `Cpu.tpidr`; the host's thread pointer is bionic's and is not touched |
| `FPCR`, `FPSR`, `NZCV` | copy; the host registers hold the guest values inside translated code, and exits to Rust save them and restore the host default FPCR |
| `mrs x, DCZID_EL0` | constant with the "prohibited" bit set, so musl's `memset` does not use `DC ZVA`; `dc zva` itself is `SIGILL` |
| `CTR_EL0`, `CNTVCT_EL0`, `CNTFRQ_EL0` | copy (readable at EL0 on both hosts) |
| `ic ivau`, `dc cvau`, `dc cvac`, … | no-op; writes to code pages are caught by the CODE bit (§2) |
| `MIDR_EL1` and ID registers, `RNDR`, `TPIDR2_EL0`, `SVCR`, `GCSPR_EL0` | their capability bits are not advertised; `SIGILL` |
| PAC in the hint space (`paciasp`, `autiasp`, `xpaclri`, …), BTI | no-op, which is the behaviour of a CPU with pointer authentication disabled; copying them would sign host x30 with host SP |
| PAC outside the hint space (`retaa`, `blraa`, `ldraa`) | not advertised; `SIGILL` |
| `nop`, `yield`, `wfe`, `wfi` | no-op |
| `svc` → `XL_SYSCALL`; `brk` → `XL_BRK`; `udf`, `hvc`, `smc` → `XL_UNDEF` | |

`AT_HWCAP` is the intersection of what the host has and what the decoder table covers with tests. Step 2 advertises FP and ASIMD only. AES, PMULL, SHA-1/2 and CRC32 are added in step 6, because OpenSSL chooses its code from these bits and TLS speed depends on them.

### FP/SIMD state

V0–V31 map to the same host registers. Generated code and the general-regs-only helpers never use them, so there is nothing to save on the TLB path. Instructions that mix a general register in (`fmov x↔d`, `scvtf`, `fcvtzs`, `umov`, `ins`, `dup`) use the remap strategy. `XlCpu` holds `v[32]`, `fpcr`, `fpsr` for the full exit.

### Finding and handling what is unsupported

1. **Before running**: `pilinux census <files>` runs `xl_classify` over the executable sections of any set of ELF files and prints unknown words by encoding group. CI runs it over the pinned package set of each step. The tables in this section were made the same way, with probe 1's decoder in place of `xl_classify`.
2. **At translation**: an unknown word does not fail translation, because the translator may be looking at a path that never runs. The block ends there with an exit that reports `XL_UNDEF(pc, word)` when reached.
3. **At run time**: the guest gets `SIGILL` at that pc, which by default ends the process with signal 4 (a shell reports 132), and the instance log gets `{pc, word, file, offset}`. pi can show it and the test suite collects it. The host never aborts.

There is no interpreter fallback. A second implementation of instruction semantics doubles what must be tested; rare complex forms are handled by a C helper inside the rewrite strategy instead.

**Unsure.** Translation speed per block. Whether the bounce path for structure loads is common enough to matter. How much of libcrypto's assembly reads registers I chose not to advertise without checking the capability bits first.

## 6. Testing

**Decision.** Five kinds of check, each with a cheap oracle. Everything that can run on the Mac runs there on every commit; the phone confirms on the real CPU, page size and address space, and is the only place where time is measured.

### T1. Single instructions against the host CPU

The guest and the host have the same instruction set, so the CPU is the reference. For each decoder class a generator produces random allocated encodings and a random state (31 registers, NZCV, 32 vector registers, FPCR, FPSR, a few pages of memory). The harness runs the word twice:

- natively, in a thunk that loads the state, executes the word and stores the state;
- through `xlat`, as a one-instruction block.

It compares every register, the flags and the memory. For memory instructions the test region is mapped so that guest address equals host address, and its content is restored between the two runs. Rules for the native side: never generate x18 as an operand (P4; x18 is tested as a spilled register only on the translated side), and run it in a child process of the *test binary* so that a word the CPU rejects is seen as a signal there. That also checks the decoder's notion of "allocated" against the CPU. Branches, system calls and exclusives are not covered here; T2 covers them.

### T2. Guest programs against golden output or a native run

Small static programs in `tests/guest/` (assembly and freestanding C, like `tests/guest.S` and `bench/` today), one behaviour each: every addressing form across a page boundary, copy-on-write after fork, stack growth, `mprotect` and faults with the exact `si_addr` and pc, signal frames and `sigreturn`, `SA_RESTART`, pipes and blocking, `execve` with `#!`, exclusives under contention, threads and futex, writes to code. Each prints lines and exits with a status.

- On the S24 the same file runs natively (it is a static Linux binary making raw system calls) and under `pilinux`; the outputs must be equal.
- On the Mac the reference is the golden file recorded from a native run, checked in beside the test.

### T3. The kernel alone

`Kernel::syscall` is a state transition that never blocks (§3), so tests drive it directly: create an instance with a `TmpFs` root, create tasks, call system calls with arguments placed in guest memory through `copy_out`, and step tasks in a chosen order from one thread. No translator, no host threads, no timing. This is where path resolution, descriptor semantics, pipe wake-up order, `wait4`, signal masks and queues, the fault table of §2, fork's reference counts and the lease protocol (with scripted interleavings) are tested. Runs under `cargo test`; the modules without `unsafe` also run under Miri.

Store tests belong here too: apply a random sequence of operations to `StoreFs` and to an in-memory model; cut the journal at every byte offset of the last record and at random earlier points; remount and run `pilinux fsck`. Compare the entire metadata tree to the model at the last complete record. Compare contents only for files whose last change was followed by a completed `fsync`, or that were not written after the last snapshot. Test size repair and torn-file reporting separately. The clean-install tree hash (T4) still includes every file's bytes.

### T4. Real commands against native Linux

A transcript is a list of commands with a root file system. It is run natively and under `pilinux`, and stdout, stderr, the exit status and a hash of the resulting tree (names, types, modes, owners, link targets, contents; not times) are compared.

| Native reference | Runs | Good for | Limits |
| --- | --- | --- | --- |
| S24 under adb: `lib/ld-musl-aarch64.so.1 bin/busybox …` in `/data/local/tmp` | on the phone | the real CPU and kernel; timing | shell uid, Android's root directory and SELinux, no chown or links |
| Linux aarch64 VM on the Mac (the `alpine:3.24` container used for Appendix A) | on the Mac, same binaries, same ISA | a real Alpine root as uid 0; `strace` for a system-call reference | a developer machine, not the CI runner |

**What "identical to native" means for step 2.** On the phone `busybox ls /` run natively lists Android's root, while under `pilinux` `/` is the guest root. The two are comparable in two ways, and step 2 requires both:

1. mount the host `/` as the guest root with `HostFs`: the translated `busybox ls /` and the native one then list the same directory with the same errors;
2. mount the extracted minirootfs as the guest root and compare the translated `busybox ls /` with the native `busybox ls <that directory>`.

For `busybox sh -c 'echo hi | cat'` the native shell on the phone finds Android's `cat` on its `PATH`; the test sets `PATH` so both runs execute busybox's.

Corpus by step: the two step-2 commands; the busybox project's own test suite, fetched at test time and run as guest scripts; musl's libc-test for threads and signals; a subset of CPython's `python3 -m test`; git and curl smoke scripts; the full `apk add`. `pilinux run --strace` prints system calls in `strace` form so a divergence can be read next to a real trace; addresses and pids differ, so this is a debugging aid and not a pass criterion.

### T5. Robustness

- Decoder fuzz: random 32-bit words. The translator must return a block or an `XL_UNDEF` stub, never crash; accepted words go through T1.
- System-call fuzz: random numbers and arguments against T3's harness. No panic, no leaked frame (the pool's counts are checked against a walk of all page tables and the page cache).
- Kill test: start `apk add` in a loop, `SIGKILL` the host process at random times, reopen, `fsck`.
- Sanitizers: `xlat` and the test binaries build with address and undefined-behaviour sanitizers on the Mac. Generated code is not instrumented; the helpers and the translator are.

### Where each runs

| | Mac, every commit (`make check`, and a macOS arm64 CI runner) | S24 over adb (`scripts/run-s24.sh`, before merging a step) |
| --- | --- | --- |
| Build | native and NDK cross build, warnings as errors | — |
| T1 | yes: Apple CPU, 16 KiB pages | yes: Snapdragon, 4 KiB pages, 39-bit addresses |
| T2 | against golden files | against native runs |
| T3, store tests, fuzz | yes | no |
| T4 | VM reference on a developer Mac; golden transcripts on the runner | adb reference |
| Census | over the pinned package set of the current step | — |
| Time | never | `bench/` ratio to native (the probe's table), fork+exec latency, the step's own budget |
| In-app | 16 KiB arm64 emulator image, from step 3 | instrumentation test in a real app process, from step 3 |

The Mac matters beyond convenience: it is our 16 KiB host and it runs the whole stack, so a 4 KiB assumption fails there first. It gives no times: it is a different CPU, and the probe's Makefile already says never to time the Mac build.

### Rejected

- **A second emulator as the oracle.** The clean-room rule excludes it, and the CPU is a better reference.
- **Only end-to-end tests.** A wrong flag in one instruction shows up as a wrong hash three steps later. T1 finds it in the class where it is.
- **Recording and replaying system calls from the native run** to compare state step by step. Addresses, pids and timing differ; the work to normalise them is better spent on T2 tests with exact expected output.

**Unsure.** Whether a hosted macOS arm64 runner is available to the project; if not, `make check` on the developer Mac is the gate. How much of the busybox suite assumes a terminal or real devices; failures that also occur natively in the VM are excluded by comparison, not by a list.

## 7. The embedding interface and containment

**Decision.** A C ABI in `include/pilinux.h`. pi wraps it in a few JNI functions. Standard streams are host file descriptors that pi supplies. The library creates its own threads and never calls into pi or the JVM.

```c
typedef struct pl_instance pl_instance;
typedef struct pl_proc pl_proc;
typedef struct pl_file pl_file;

struct pl_mount  { const char *host_dir, *guest_path; uint32_t flags; };     /* PL_MOUNT_RDONLY, PL_MOUNT_NOMODE */
struct pl_config {
    uint32_t abi;                    /* PL_ABI_VERSION */
    const char *store_dir;           /* object store, in app-private storage */
    uint64_t ram_bytes;              /* frame pool, default 1 GiB */
    uint32_t max_tasks;              /* default 512; fork fails with EAGAIN beyond */
    uint32_t cpus;                   /* what the guest sees, default min(host, 4) */
    int log_fd;                      /* diagnostics, one JSON line each; -1 = none */
    const struct pl_mount *mounts; size_t nmounts;
    const char *const *dns; size_t ndns;      /* written to /etc/resolv.conf */
    uint32_t flags;                  /* PL_FAULT_GUARD */
};
int  pl_open(const struct pl_config *, pl_instance **out);    /* mounts, replays the journal */
int  pl_close(pl_instance *);                                 /* kills every guest process, snapshots */
const char *pl_last_error(pl_instance *);

struct pl_spawn {
    const char *const *argv; const char *const *envp; const char *cwd;
    int stdin_fd, stdout_fd, stderr_fd;      /* host descriptors, duplicated by us; -1 = /dev/null */
};
int  pl_spawn(pl_instance *, const struct pl_spawn *, pl_proc **out);
int  pl_wait(pl_proc *, int64_t timeout_ms, int *status);     /* Linux wait status */
int  pl_kill(pl_proc *, int signo);                           /* the process group of the spawned process */
void pl_proc_free(pl_proc *);

int  pl_file_open(pl_instance *, const char *path, int flags, int mode, pl_file **out);
long pl_file_read(pl_file *, void *buf, size_t n, int64_t off);
long pl_file_write(pl_file *, const void *buf, size_t n, int64_t off);
int  pl_file_close(pl_file *);
int  pl_stat(pl_instance *, const char *path, struct pl_stat *out);
int  pl_readdir(pl_instance *, const char *path, pl_dirent_cb cb, void *ctx);  /* called on the caller's thread */
int  pl_mkdir(pl_instance *, const char *path, int mode);
int  pl_remove(pl_instance *, const char *path);
int  pl_rename(pl_instance *, const char *from, const char *to);
```

- **Running a command** is `pl_spawn` + `pl_wait`. pi creates three pipes (`ParcelFileDescriptor.createPipe`), passes one end of each and reads or writes the other ends with ordinary streams. Back-pressure is the pipe's. Exit code and terminating signal come from the wait status.
- **Return values** are 0 or a negative code: a Linux errno for guest-level failures (`-ENOENT` from `pl_stat`), or `PL_E_FAILED` when the instance is dead, `PL_E_ARG`, `PL_E_ABI`.
- **Threads.** All functions may be called from any thread. `pl_spawn` returns once the process exists. Guest tasks run on threads we create, named `pl-<pid>`.
- **Not in the interface, on purpose**: terminals, ports to listen on, guest-to-host callbacks. `pl_config.dns` exists because an Android app cannot read the resolver configuration from a file; pi takes it from the active network (§8, step 6).

### What a failure can and cannot take down

| Failure | What happens |
| --- | --- |
| Guest program crashes (bad pointer, abort, stack overflow) | A guest signal by construction (P1). The process ends with a signal status; pi sees it in `pl_wait`. |
| Guest executes an instruction we do not support | Guest `SIGILL`, a log line with pc, word and file (§5). |
| Guest runs away (loop, fork storm, memory, disk) | `pl_kill` reaches every task within one loop iteration (§3). `max_tasks` and `ram_bytes` bound the rest; disk is bounded by the host's free space, which `statfs` reports. |
| Bug in the Linux layer that panics | Caught by `catch_unwind` at the top of the task loop, of each `pl_*` call and of the timer thread. The instance is marked failed: every task is kicked and its thread ends, every later call returns `PL_E_FAILED` with the panic message from `pl_last_error`. The store holds everything up to the last complete journal record. pi closes the instance and opens a new one. |
| Bug in the Linux layer that aborts: host stack overflow, allocation failure in the Rust allocator | Not contained in-process. Reduced by design: no recursion on guest-controlled depth, guest-sized buffers allocated with `try_reserve`, guest memory bounded by the pool. |
| Bug in the translator: wrong code that faults (host `SIGSEGV`, `SIGBUS`, `SIGILL` on one of our threads) | Without the guard below, the process dies. |
| Bug in the translator or in `unsafe` Rust that writes to valid host memory outside the pool | Not contained by anything in-process. P1's pool check at TLB fill makes the common form (a bad TLB entry) impossible; a mis-encoded host instruction is not covered. |

**The fault guard** (`PL_FAULT_GUARD`, off by default). The library installs handlers for `SIGSEGV`, `SIGBUS`, `SIGILL` and `SIGTRAP` on an alternate stack. If the faulting thread is one of ours and the pc is in a code arena or in `xlat`, the handler marks the instance failed and rewrites the saved context so the thread returns from `xl_run` into the failure path; otherwise it forwards to the previously installed handler. This is the technique native crash reporters use inside ART processes. It is the one exception to "no host signal handlers" (P2), it exists only for containment, and it must be ordered correctly with any crash reporter pi has. I would not enable it before step 3 proves it under ART.

**Recommendation to pi, to be decided by the user.** Host the library in a separate process of the app, declared in the manifest (`android:process=":linux"` on a service), and talk to it over Binder, passing the three pipe descriptors. That process is created by the system for an app component; it is not a child process and the phantom process killer does not apply to it. All guest processes still live in that one host process, so nothing in this design changes. Every row of the table above then ends with "the service process dies, pi restarts it and reopens the store", and pi's own process is never at risk. The brief says "inside the app's own process"; a service process of the same app satisfies the Android constraints behind that sentence, but it is an architectural choice for pi, and long tasks then need a foreground service. Without it, containment is best effort as the table says.

### Rejected

- **Output through callbacks** (`on_stdout(bytes)`). Our threads would have to attach to the JVM and call up into Kotlin, and a slow consumer would block a guest task inside pi's code.
- **A pull call** (`pl_read(proc, stream, …)`). Workable and independent of host descriptors. Rejected as the primary form because descriptors already give blocking, polling and back-pressure on both platforms, and the command-line driver can pass its own 0, 1, 2, which makes the differential tests trivial.
- **Letting pi read `<store>` directly.** The host files are objects named by number (§4).
- **`fork` of the host process for isolation.** Forbidden by the constraints.

**Unsure.** Whether pi wants a per-command timeout in the interface or implements it with `pl_wait` and `pl_kill`. Whether the fault guard can be made reliable with ART's own handler chain on all Android versions pi supports.

## 8. The order of steps

Each step ends with a test that passes or fails, and names the assumption most likely to be wrong. Times are budgets to report against, measured on the S24 as in probe 1 (minimum of 5).

### Step 2: busybox runs (the given target, in three parts)

**2.0 Executable memory in an app process (a day, before anything else).** Wrap probe 1 in a JNI function inside a minimal test app. Run `arith` and `qsort` from an app process on the S24 and on a 16 KiB arm64 emulator image, once with the current `mprotect` switching and once with two mappings of one memory object (writable view and executable view, from `memfd_create` or `ASharedMemory_create`).
- Exit test: both variants print the native checksums in both environments.
- Riskiest assumption: an app may map shared memory executable. If only `mprotect` switching works, a code cache cannot be written while another thread executes it, and step 5 needs one cache per thread or a stop of the mm for every new block.

**2a `busybox ls /`.** Build: the `xlat/` library with the decoder table, the new register map, FP/SIMD state and loads/stores, the missing integer classes, `mrs`/`msr`, `brk`, exclusives, precise faults, `XL_UNDEF`; the Rust kernel with the frame pool, page table, fault handling, the ELF loader for a PIE with an interpreter, the initial stack, `HostFs`, and the 15 system calls of the real trace (Appendix B). One task, no fork.
- Exit test: on the S24, both comparisons of §6 ("identical to native") pass for stdout, stderr and status; `make check` passes T1 for every class in the table on the Mac and the phone; the census over busybox and musl reports no unknown word except FP/SIMD data-processing words, which are added as runs reach them.
- Report: blocks and bytes translated, time from `pl_spawn` to exit, `--regprof`.
- Riskiest assumption: the decoder table's operand roles are right for the FP/SIMD classes. T1 is what finds a wrong role, so T1 is built first.

**2b `busybox sh -c 'echo hi | cat'`.** Add: fork with copy-on-write, `execve` from a running process, `wait4`, pipes, the blocking/retry loop, signal delivery and `rt_sigreturn`, the poll at safe points, and 12 more system calls.
- Exit test: output and status equal to native on the S24 and equal to the VM reference on the Mac; the T2 tests for fork, pipe, wait and `SIGCHLD` pass; `bench/` geometric mean with the poll and the new register map is at most 2.0× (1.799× today), each change measured separately as in probe 1.
- Report: time for 1,000 × `busybox true` from a `busybox sh` loop against native.
- Riskiest assumption: translation at program start is cheap enough. Every `execve` starts with an empty code cache in this step. If 1,000 starts take more than 10× native, sharing translations moves from step 4 to here.

### Step 3: inside the app, on 16 KiB, behind the real interface

Build `libpilinux.so`, `pilinux.h` as in §7, the JNI wrapper and an instrumentation test app; `catch_unwind` at the three entry points; the failed-instance path; the fault guard behind its flag.
- Exit test: the step-2 commands pass when run from an app process on the S24 and on a 16 KiB emulator image; an injected panic and an injected wild store in generated code each leave the test app alive (the second with the guard on) and the instance reports failure; the same with the library in a separate service process.
- Riskiest assumption: nothing in the app sandbox (SELinux domain, seccomp filter, ART's signal chain) behaves differently from the adb shell in a way that reaches our design.

### Step 4: a writable system and the single-threaded world

Build: `StoreFs` with journal, snapshot and `fsck`; `TmpFs`, `DevFs`, the first `ProcFs` entries; the page cache and guest file mappings (`MAP_PRIVATE`), `mremap`, `madvise`; locks; `#!`; the rest of the file system calls; process groups; `pl_file_*`; the first install of §4. Code caches are shared across fork and kept per executable image across `execve` (possible because of P5: the same file is always mapped at the same address).
- Exit test: the minirootfs installs through `pl_file_write` + `busybox tar`, and its tree hash equals the same tarball unpacked in the VM; the busybox test suite has the same set of failures as in the VM; the kill test of §6 passes 1,000 kills; `apk --version` and `apk info` run (first program with several shared libraries: libapk, libcrypto, libz).
- Budget: the busybox suite within 5× of the VM's time when both run on the Mac; 1,000 × `busybox true` within 5× native on the S24.
- Riskiest assumption: the journal and the order of object and record writes are correct at every kill point.

### Step 5: threads

Build: thread `clone`, futex, run-lease revocation, TLB flush across tasks, per-task signals and `tgkill`, alternate stacks, timers, `membarrier` (as a revocation), `prctl` names, `sched_getaffinity`, `epoll`, `eventfd`.
- Exit test: publish the full functional and regression results from musl's libc-test. Require failure parity with the VM except for the explicitly deferred interfaces: robust and priority-inheritance futexes (§3), sockets (step 6), SysV IPC and named semaphores (below). A T2 stress test with 8 threads doing atomics, `mmap`/`munmap` and `fork` runs for 10 minutes on the S24 and on the Mac with the pool's reference counts consistent at the end.
- Report: time spent in revocation in that test.
- Riskiest assumption: the lease protocol is both correct and cheap. Measure revocation in the actual goal programs in step 7 before deciding whether to replace it with the upgrade named in §3.

### Step 6: network and crypto

Build: sockets over host sockets (`AF_INET`, `AF_INET6`, stream and datagram, non-blocking, the options in the traces), `AF_UNIX` pairs inside the kernel, `ppoll`, `pselect6`, `sendto`/`recvfrom`/`recvmsg`, `getsockname`; `/etc/resolv.conf` from `pl_config.dns`; `getrandom`; decoder classes for AES, PMULL, SHA, CRC32, structure loads/stores, LSE, and their capability bits.
- Exit test: `busybox wget` of an HTTP URL, `apk update`, and `apk add curl` followed by `curl -sS https://…` produce the same bytes as native; a T2 test hashes 100 MiB with OpenSSL and matches; the census over the curl package set has no unknown word in an advertised class.
- Budget: OpenSSL SHA-256 and AES-GCM within 3× native.
- Riskiest assumption: an Android app's network sandbox allows what musl's resolver and the guest tools do (UDP to the link's DNS servers, the socket ioctls and options they use). Interface enumeration through netlink is restricted for apps; if a tool needs it we answer from a fixed list.

### Step 7: `apk add python3 git curl` works

No new subsystem; this step is the long tail. Measure lease drain and stop-to-resume in the goal programs before considering the §3 grace-period upgrade. The reference run (*measured* in the VM: 26 packages, 65.5 MiB, 4 s including download, 58 distinct system calls for apk, 78 across apk plus the three smoke runs) gives the list: `fchownat`, `utimensat`, `linkat`, `memfd_create` with `execve` of `/proc/self/fd/N`, `flock`, `fstatfs`, `sysinfo`, `setsid`, `prlimit64`, and whatever the census and the first runs show.
- Exit test, on the S24 inside the test app: `apk add python3 git curl` exits 0 and the tree hash equals the VM's; then
  - `python3 -c` importing `json, hashlib, threading, subprocess, sqlite3, ssl`, starting a thread and a subprocess, prints the reference output; a fixed subset of `python3 -m test` (`test_grammar`, `test_long`, `test_float`, `test_struct`, `test_threading`, `test_subprocess`, `test_os`) has the same result as in the VM;
  - `git init`, add, commit, log, status, gc, and a clone over HTTPS of a small public repository, produce the same object ids;
  - `curl` downloads the package index over HTTPS with the same hash;
  - the kill test passes during the install; the app survives 100 install/uninstall cycles without the pool or the store growing.
- Budget: `apk` cannot run natively on the phone as root, so the install is timed on the Mac against the VM: within 5× of the VM's time for the same command with packages already downloaded. Python start (`python3 -c pass`) under 1 s on the S24.
- Riskiest assumption: memory and start-up time are acceptable for Python. libpython is 661,303 instructions (*measured*); at 9 host words per instruction a fully translated copy would be 24 MiB, and every `python3` start needs the image-keyed cache of step 4 to avoid translating its start-up path again.

### After the goal, not ordered here

Shared writable file mappings and truncation semantics; permission checks for non-root; sharing one check across accesses off one base; a return-address predictor for `RET`; per-page code invalidation; a native tar importer; a read-only base layer. SysV IPC and named semaphore mappings (`sem_open`/`sem_close`) wait until a program in the goal needs them.

### Why this order

- 2.0 and step 3 come early because they are cheap and can invalidate assumptions everything else rests on.
- The store comes before threads because every later test corpus (busybox suite, libc-test, apk) needs a writable root, and because single-threaded shell work is most of what a Bot does.
- Threads come before network because Python creates threads (*measured*) and git and curl can, and a network bug is easier to find when threads are already trusted.
- Crypto instructions come with the network because TLS is where they matter.

## 9. Open points

### Decisions that are the user's, not mine

1. **Separate service process** (§7). The design works in pi's main process; containment is much stronger in a service process of the same app. This is a change to pi's architecture and to how "inside the app's own process" is read.
2. **The meaning of "identical to native" for `ls /`** (§6). I defined two comparisons; if the intent was only the second (guest root is the minirootfs), the first can be dropped.
3. **Default memory and task limits** (`ram_bytes` 1 GiB, `max_tasks` 512, `cpus` 4).
4. **Whether a CI runner on macOS arm64 exists**, or `make check` on the development Mac is the gate.
5. **How the minirootfs reaches the phone**: inside the APK or downloaded. The design is the same; only Google Play policy differs, and that reading is the user's.

### Things I do not know and how each gets answered

| Unknown | Answered by |
| --- | --- |
| Two mappings of one memory object, one executable, in an app process | step 2.0 |
| Translation time per block and per program start | step 2a report, step 2b budget |
| Cost of the safe-point poll | step 2b, measured alone on `bench/` |
| Whether the static register choice holds dynamically | `--regprof` in step 2a |
| Whether compare-and-swap is enough for every exclusive pair in the goal | T2 contention tests, libc-test in step 5 |
| Host thread creation cost per fork | step 2b report |
| Journal correctness | kill and cut tests, steps 4 and 7 |
| Revocation cost with many threads | step 5 report |
| What an app's network sandbox blocks | step 6 on the S24 inside the test app |
| Fault guard under ART | step 3 |
| Memory returned to the host on 16 KiB pages | step 7 cycle test on the emulator image |

### Known deviations from Linux that the design accepts

- No address randomisation; 39-bit addresses; no vDSO.
- An exclusive store succeeds if the value is the same as at the exclusive load, even if it changed in between.
- Existing `MAP_PRIVATE` mappings can keep older cached pages after a file `write()`. POSIX leaves that visibility unspecified. Revisit if a program in the goal corpus privately maps a file and expects to see another process's `write()` to it.
- Anonymous `MAP_SHARED` works for data and futexes, but `mmap` and `mprotect` reject `PROT_EXEC` on shared mappings with `EINVAL`. A write through another mm's alias cannot invalidate translated code with a stop confined to the writer's mm. Revisit for a guest JIT that maps the same memory writable and executable through shared aliases (as some JavaScript engines do); none of python3, git, curl, apk or BusyBox does this.
- Truncating a privately mapped file can leave its existing snapshot pages unchanged. A shared StoreFs/TmpFs page wholly beyond the new EOF reads as zeros if that address space already touched it; a first touch raises `SIGBUS` as on Linux. Revisit when a goal program relies on `SIGBUS` after a concurrent shrink.
- Shared file mappings cannot be executable. Only TmpFs shared file mappings can be writable. Futex words on these mappings are keyed by file and offset, as on Linux, so processes that map one file meet (decision of 2026-11-29). A read-only shared HostFs mapping may see a host edit on first touch but does not see it on a resident frame.
- The pool cannot reclaim a mapped clean page. If allocation still fails after reclaiming idle cache frames, the faulting process is killed instead of paging out another mapping.
- A store that rewrites instructions of the block it is in takes effect at once: the store runs alone and what follows is translated from the new bytes, also without the cache maintenance and `ISB` a real CPU needs before it is guaranteed to see them (§2 "Code and writes to code").
- An unaligned SP used as a base does not raise `SIGBUS`.
- Root is granted every file access; other uids are too, until mode checks are added.
- No terminal, no job control, no core files, no `ptrace`, no namespaces.
- A write to a `HostFs` mount on shared storage has no mode bits, links or ownership.

## Appendix A. Measurements made for this document

Made on 2026-11-18. Inputs: `alpine-minirootfs-3.24.4-aarch64.tar.gz` (sha256 `4b14c18f…98a8de`), the `alpine:3.24` container image run in a Linux aarch64 VM on the development Mac (Apple M4, 16,384-byte pages), the NDK's `llvm-objdump` and `llvm-readelf`, and the S24 over adb. Scratch files are in `/tmp/pi-linux-design-work` and are not part of the repository; the steps are short enough to repeat, and `pilinux census` (§5) replaces the ad-hoc scripts.

**The hosts.** S24: 4,096-byte pages, 39-bit user addresses (stack at `0x7f_c175_4000`), CPU features include `atomics aes pmull sha1 sha2 sha3 sha512 crc32 paca pacg bti`, no SVE. Mac: 16 KiB pages, LSE, AES, SHA, PAuth, BTI, SME.

**The two binaries of step 2.**

| | busybox | ld-musl |
| --- | ---: | ---: |
| Type | PIE, `PT_INTERP` = `/lib/ld-musl-aarch64.so.1`, needs only libc | shared object, is also libc |
| Segment alignment | 64 KiB | 64 KiB |
| `PT_TLS`, PAC/BTI notes | none | none |
| Instruction words | 174,450 | 92,946 |
| Loads and stores | 48,041 (27.5%) | 23,826 (25.6%) |
| `svc` sites | 0 | 484 |
| Accepted by probe 1's decoder | 98.79% | 87.86% |
| Host words emitted per accepted instruction, stage 4 | 9.15 | 8.69 |

Method for the last two rows: a scratch harness includes `probe/translate.c` unchanged, replaces `fail` with a jump back to the harness, and calls `instruction()` on every word that `llvm-objdump` lists. Each word is translated alone, so exit stubs are counted once per branch.

- System instructions in musl: `svc` 484, `dmb ish` 126, `mrs TPIDR_EL0` 91, `brk #1000` 50 (195 more in busybox), `mrs FPCR` 18, `mrs FPSR` 9, `msr FPSR` 3, `msr FPCR` 2, and one each of `msr TPIDR_EL0`, `mrs DCZID_EL0`, `dc zva`. Exclusives: 120 `ldaxr`, 120 `stlxr`. No LSE, no `ld1`/`st1`, no literal loads, no prefetch.
- Static register use in busybox + musl, share of instructions naming the register: x0 33.8%, x1 17.0%, sp 15.2%, x30 12.3%, x19 9.4%, x2 9.0%, x20 6.3%, x21 4.5%, x3 4.5%, x22 3.6%, x23 2.9%, x4 2.7%, x24 2.3%, x25 1.9%, x29 1.8%, x5 1.7%, x26 1.7%, x27 1.6%, x28 1.4%, x6 1.2%, x7 0.9%, x8 0.7%, x16 0.5%, x9 0.4%, x10–x13 0.3% each, x17 0.3%, x14 0.2%, x15 0.1%, x18 0.06%.
- Minirootfs: 83 regular files, 335 symlinks, 97 directories, no hard links, 8.5 MiB.

**The final system** (`apk add python3 git curl` in the container).

- 26 packages installed, 65.5 MiB in 49 packages, 4 s including download. Afterwards 1,520 regular files, 516 symlinks, 237 directories, no hard links.
- 130 ELF files with 5,094,467 instruction words; probe 1's decoder accepts 97.71%. The rejected 116,440 by class are the table in §5. Largest: libpython 661,303, git 560,708, libcrypto 522,182, libstdc++ 337,391, libsqlite3 309,384.
- System registers named anywhere: `TPIDR_EL0` 1,103, `FPCR` 99, `FPSR` 37, and under ten each of `TPIDR2_EL0`, `RNDR`, `RNDRRS`, `CTR_EL0`, `MIDR_EL1`, `GCSPR_EL0`, `CNTVCT_EL0`, `SVCR`, `DCZID_EL0`.
- System calls under `strace -f`, distinct names: apk 58, Python smoke 38, git smoke 48, curl smoke 35, union 78. Real Linux answers time queries from the vDSO, so `clock_gettime` and `gettimeofday` are missing from these counts and will be real calls for us.
- apk's most frequent: `read` 9,736, `write` 2,017, `mmap` 1,964, `munmap` 1,946, `fchownat` 1,692, `renameat` 1,570, `unlinkat` 1,566, `openat` 1,499, `utimensat` 1,391, `symlinkat` 479, `mkdirat` 126, `mremap` 45. One `memfd_create` whose content is then run with `execve("/proc/self/fd/7")`. One `flock`.
- Every `mmap` in the four traces is `MAP_PRIVATE`. File mappings appear only as read-only, read-execute, and read-write fixed (the loader).
- `clone`: 20 with only `SIGCHLD` (fork), 1 with `CLONE_VM|CLONE_VFORK`, 1 thread creation. Futex operations: `WAIT`, `WAIT_PRIVATE`, `WAKE_PRIVATE`. `ioctl`: only `TIOCGWINSZ`. `fcntl`: `F_SETFD`, `F_GETFD`, `F_GETFL`, `F_SETFL`, `F_DUPFD_CLOEXEC`, `F_ADD_SEALS`.
- Sockets: IPv4 UDP and non-blocking TCP, one IPv6 UDP socket, `connect`, `bind`, `getsockname`, `setsockopt` (`TCP_NODELAY`, `TCP_CORK`, `SO_KEEPALIVE`, keep-alive timers), `ppoll`, `pselect6`, `eventfd2`, `epoll_create1`.
- Paths under `/proc` and `/dev`: `/dev/null`, `/proc/self/fd`, `/proc/self/fd/N`, `/proc/N/stat`, `/proc/sys/vm/overcommit_memory`, `/proc/sys/vm/memfd_noexec`.

## Appendix B. The system calls of step 2

From `strace -f` of the two target commands in the container. When busybox is executed directly the kernel maps both images, and musl finds that the only needed library is itself, so user space opens and maps no file.

| Part | Calls (aarch64 number) |
| --- | --- |
| 2a, `busybox ls /` (15) | `execve` 221, `set_tid_address` 96, `brk` 214, `mmap` 222 (anonymous; fixed `PROT_NONE` guard), `mprotect` 226, `munmap` 215, `getuid` 174, `ioctl` 29 (`TIOCGWINSZ` → `ENOTTY`), `newfstatat` 79, `openat` 56, `fcntl` 25 (`F_SETFD`), `getdents64` 61, `close` 57, `writev` 66, `exit_group` 94 |
| 2b, `busybox sh -c 'echo hi \| cat'` (12 more) | `getpid` 172, `getppid` 173, `rt_sigaction` 134, `rt_sigprocmask` 135, `rt_sigreturn` 139, `pipe2` 59, `clone` 220 (flags = `SIGCHLD`), `dup3` 24, `wait4` 260, `read` 63, `write` 64, `sendfile` 71 (returns `EINVAL` when the input is a pipe; busybox then uses `read`/`write`) |

Any other number returns `ENOSYS` and writes one log line with the number and pc, so the list for the next step writes itself.

## Clean-room note

This document was written under the rule in `docs/probe.md`. No source code or design document of any emulator, binary translator or user-space kernel was read or searched for. The inputs were the repository, the Arm architecture as documented in its reference manual, Linux and Android documentation, the Alpine binaries and traces of them running on real Linux.
