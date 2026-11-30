# pi-linux design

pi-linux runs unmodified Alpine Linux aarch64 programs inside an Android app (and on Apple Silicon macOS for testing) without host `fork`, host `execve`, or host page-fault interception. A C11/assembly translator (`xlat/`) turns guest aarch64 instructions into host aarch64 code with a software MMU, and a Rust kernel (`kernel/`) implements Linux in user space.

For detailed subsystem designs see [kernel-lock.md](kernel-lock.md), [page-cache.md](page-cache.md), [code-invalidation.md](code-invalidation.md), and [translation-cost.md](translation-cost.md). For user rulings see [decisions.md](decisions.md); for measurements see [results.md](results.md); for the Android JNI/artifact contract see [embedding.md](embedding.md); for current capability limits see [boundary.md](boundary.md).

## Core invariants and terms

- **P1 (Pool containment).** Translated code reads and writes only frames inside the instance's reserved frame pool, through TLB entries verified by the refill path to lie inside the pool. A wild guest pointer misses the page table and becomes a guest `SIGSEGV`.
- **P2 (No host MMU or signal dependence).** Guest memory semantics never rely on host page faults, host `mprotect`, or host signals. This lets 4 KiB guest pages work identically on 4 KiB and 16 KiB hosts and stays out of ART's signal chain. (The opt-in `PL_FAULT_GUARD` containment handler in §7 is the single exception.)
- **P3 (Decode-before-execute).** A 32-bit guest word is executed on the host only if the decoder recognised it. Unknown words end the block and deliver a precise guest `SIGILL`.
- **P4 (Platform register hygiene).** Host `x18` is never read or written by generated code or assembly stubs (reserved by Android/Darwin).
- **P5 (Deterministic guest layout).** Fixed virtual bases, no ASLR. pi-linux is not a security boundary, and identical guest addresses make differential runs and arena reuse comparable.

Terms: **task** = one guest thread (`Cpu` + host thread); **process** = thread group; **mm** (`Space` in Rust) = one guest address space (VMAs, page table, code arena); **frame** = 4 KiB host memory in the pool; **safe point** = point in translated code where guest state is exact between two instructions; **run lease** = a task's right to be executing inside `xl_run` for its mm.

---

## 1. Language and module boundary

- The translator (`xlat/`) uses C11 and aarch64 assembly. It builds as `libxlat.a` and declares its public API in [`xlat/include/xlat.h`](../xlat/include/xlat.h).
- The kernel (`kernel/`) uses Rust with only `std` and `libc`. It links with `libxlat.a` to build `libpilinux.{so,dylib}` and the `pilinux` CLI (`cli/`). The public C embedding ABI is in [`include/pilinux.h`](../include/pilinux.h).

### The boundary

Rust owns threads, control flow, and all Linux policy. C knows nothing about Linux and **never calls into Rust** (no callbacks, no Rust frame below a C frame, so panics never unwind across FFI). Every translator exit returns an `XlExit` enum from `xl_run(XlCpu *)` with precise guest state in `XlCpu`.

- **Precision rule.** A guest instruction commits guest-visible state only after every address translation it requires has succeeded (writeback follows access; cross-page stores check both pages before committing). Cold memory paths carry the faulting guest PC directly.
- **Blocks stop at guest page boundaries** so fetching from the next page faults only when execution reaches it, and each translated block belongs to exactly one guest page.
- **Two exit depths.** TLB refills stay in general-regs-only C (`-mgeneral-regs-only`, no FP/SIMD save). Indirect-cache misses first probe the block table's primary hash slot in assembly (`xl_indirect`, general regs only). Translating a block or returning to Rust saves/restores all 31 general and 32 vector registers plus FPCR/FPSR.
- **`XlCpu` ABI check.** `XlCpu` is a public prefix of a C-owned `Cpu` struct mirrored by hand in `kernel/src/xl.rs`; `xl_abi_check` verifies field offsets at startup and refuses to run on mismatch.
- **Panic policy.** Rust builds with `panic = "unwind"`; task loops, `pl_*` entry points, and the timer thread wrap execution in `catch_unwind` (§7).

### Rejected

- **All C.** Rejected for the kernel because shared, long-lived state (descriptors, process tree, mounts, inodes, signal queues) benefits from Rust's ownership and borrow checks.
- **All Rust (including translator).** Translator bugs are encoding mistakes Rust's type system does not catch; the emitter would be `unsafe` bit arithmetic either way, and assembly stubs stay assembly.
- **Go, JVM, and C++.** Go and the JVM use runtimes with their own threads and signal handlers, which would violate P2.
- **C-to-Rust callbacks instead of return events.** Rejected so exec, exit, signal delivery, and leases stay ordinary Rust control flow with no cross-FFI unwind hazard.

---

## 2. Guest address space and memory

Guest pages are always **4 KiB** (`AT_PAGESZ = 4096`) inside a **39-bit** (512 GiB) address space, matching Android's 39-bit arm64 user VA space.

| Guest range | Use |
| --- | --- |
| `0x00_0000_0000`–`0x00_0000_FFFF` | Never mapped |
| Link address | Non-PIE executables (`ET_EXEC`) |
| `0x10_0000_0000` | PIE main image; `brk` starts at the page after its last segment |
| Below `0x6F_FFFF_F000` (top-down) | `mmap` without fixed address |
| `0x70_0000_0000` | Program interpreter (`ld-musl`) |
| `0x7F_FF7F_0000`–`0x7F_FFFF_0000` | Main stack (8 MiB VMA reserved up front, frames faulted on demand) |
| `0x7F_FFFF_0000` | Read-execute signal-return trampoline page |
| `0x7F_FFFF_1000` | Read-only shared `vvar` clock calibration page |
| `0x7F_FFFF_2000` | Read-execute `linux-vdso.so.1` ELF (`AT_SYSINFO_EHDR`, macOS and Android) |

### Frame pool and software page table

- **Frame pool (`kernel/src/mm/pt.rs`, `kernel/src/host/pool.rs`).** The pool reserves `ram_bytes` with `MAP_PRIVATE | MAP_ANON | MAP_NORESERVE`. The default is `clamp(MemTotal / 8, 256 MiB, 1 GiB)`. The reservation lasts until the instance closes, so stale host pointers from a racing guest thread still point into valid pool memory. Recycled frames are handed out lowest-index-first (`BinaryHeap<Reverse<usize>>`) and zeroed on allocation. Host pages are not currently returned via `madvise(MADV_DONTNEED)`; RSS returns to the OS when the instance closes. On exhaustion, `reclaim` drops unmapped (`refs == 1`) live frames first, then unmapped snapshot frames; if still empty, the faulting process is killed (`SIGKILL`).
- The three-level software page table uses 9 bits per level. Its tables occupy pool frames, which the kernel frees only when it destroys the mm. Leaf PTE bits: `0..2` = R/W/X currently permitted without kernel work, `3` = `CODE` (blocks translated from this page), `4` = `SHARED` (fork copies unchanged, no COW), `12..63` = host frame address.
- **Lock-free refill.** `pt_lookup` in `xlat/mmu.c` walks the table with atomic loads and no lock. This is safe because the kernel only adds entries and tables while sibling tasks hold run leases. Removing or weakening an entry requires revoking sibling leases first (§3). Before filling the 256-entry XOR-indexed per-task TLB, the refill checks that the frame lies inside the pool (P1).
- The kernel walks the page table one page at a time with raw pointers, without creating Rust references to memory a sibling thread may write. It returns `EFAULT` on missing or forbidden pages or EOF bus errors.

### Files in memory

Two separate caches keep private/executable code immutable while shared mappings stay coherent with `write()` (full design: [page-cache.md](page-cache.md)):

- **Snapshot cache** (`MAP_PRIVATE` file mappings, ELF segments, and read-only shared `HostFs`): keyed by `(device, inode, mtime, ctime, size, offset)`. Private writes COW; descriptor writes do not modify resident snapshot frames.
- **Live file pages** (`MAP_SHARED` on `StoreFs` and `TmpFs`): keyed by `(device, inode, page)`. StoreFs shared mappings are read-only and publish descriptor writes into resident frames after updating the object and journal; TmpFs maps its own `TmpObject` pool frames directly and permits `PROT_WRITE` from `O_RDWR` (including `mprotect`). Neither backend performs write-back, so `msync` only validates arguments.
- **Shrink & EOF.** First touch of a page wholly beyond EOF raises `SIGBUS` (`BUS_ADRERR`). Shrinking clears resident frames in place without removing PTEs or stopping other spaces (decision D13). Live mappings pin StoreFs inodes through unlink.

### Code and writes to code

- When the translator reads a page it sets `CODE` by compare-and-swap (preventing races with faults setting `W`). If `W` is already set (RWX mapping), `xl_run` returns `XL_CODE_WRITABLE` so Rust clears `W` first.
- Writing, unmapping, remapping, or removing `PROT_EXEC` from a `CODE` page retires only the blocks of the affected guest page range under the mm stop ([code-invalidation.md](code-invalidation.md)). Full flushes happen when the 32 MiB arena fills, when retired code exceeds `max(live, 1 MiB)`, or on the first code event in a fork-shared arena (which detaches or flushes in place and clears `code_shared`).
- A store into the page holding the storing instruction runs that single instruction unpublished via `xl_cpu_step` so the store completes and subsequent code translates from the new bytes.
- Up to 8 idle arenas are retained per instance keyed by `(main, interpreter)` `FileId` for reuse across `execve`, validated byte-for-byte over up to 1,024 saved executable pages.

### Rejected

- **Guest VA = host VA + constant with host MMU.** Breaks 4 KiB semantics on 16 KiB hosts, conflicts with 39-bit VA space shared with ART, cannot implement `fork` without host `fork`, and requires host `SIGSEGV` handlers (violates P2).
- **One host `mmap` per guest mapping.** Breaks 4 KiB partial unmaps on 16 KiB hosts, shares host VMA limits with the app, and turns guest `munmap` races into host crashes.
- **Host `mmap` of store files.** Host `SIGBUS` on truncation and host-mapping lifetime tracking against every TLB entry.
- **Matching guest page size to host page size.** Causes guest behavior to diverge between 4 KiB phones and 16 KiB hosts/phones.

---

## 3. Processes, threads, and locking

Each guest task has one host thread with a 512 KiB stack. A syscall handler that must wait returns a reason without committing changes. The task loop releases the kernel lock, parks, and retries the syscall from the start when it wakes. PID 1 is reserved for an internal virtual reaper so orphans are collected without a guest `init`.

### Kernel lock, narrow waiters, and per-space lock

Full design and measurements: [kernel-lock.md](kernel-lock.md).

- **One kernel mutex** guards processes, signals, descriptors, futexes, timers, and the VFS.
- **Narrow waiters (`kernel/src/task/waker.rs`).** Tasks parked in `futex`, `wait4`, `nanosleep`, or pipe I/O sleep on per-task condition variables rather than a single global broadcast variable. This eliminates 93–100% of futile wake-ups. Every notifier still holds the kernel lock so no wake-up can be lost.
- **Per-address-space lock (`kernel/src/task/mmlock.rs`, `fastfault.rs`).** Each `Space` protects its `Mm` with its own mutex. The kernel lock comes before the space lock, then the pool or file backing lock. Debug and runtime checks panic if a caller violates that order. Simple anonymous and permission-upgrade faults run under the space lock alone while keeping the task's run lease. This avoids the kernel lock for about 92% of Go page faults.
- **Unlocked exit teardown.** Dropping the last task's `Space` and snapshotting its exclusive arena for the idle cache run outside the kernel lock before a brief final hold publishes the exit.

### Run leases and safe points

A task holds a run lease on its `Space` while inside `xl_run` (and across a fast-path fault). Operations that remove or weaken PTEs, flush/invalidate code, or fork/exec/exit_group in a multi-threaded mm set `stop`, call `xl_kick` on running siblings, wait until only the caller's lease remains (parked tasks hold no lease and are not waited for), perform the change + TLB/code flush, and resume.

- **Safe points.** `xl_kick` stores `1` to `cpu->poll`. Generated code checks this byte without modifying NZCV at every backward direct branch and every indirect branch, and at dispatcher entry. This bounds stop latency to one loop iteration.
- **Direct copy-out and signal-frame fast path.** Syscall outputs and signal-frame writes first check under the lock whether all destination pages are present, writable, private, and free of `CODE` (and fork-shared exec). When true, they copy directly without stopping siblings; otherwise the handler fails with `mm::Fail::RetryStopped`, which reaches the task loop as `Outcome::RetryStopped` (never as a number), and the whole call runs again under a lease stop. Additive VM changes (`brk` growth, non-overlapping `mmap`, widening `mprotect`) also skip stops when safe.

### Code arenas and threads

Threads of one mm (and `vfork` children, plus fork siblings until either side mutates an executable mapping) share one code arena concurrently with no runner lock:

- **No switching from RW to RX.** Every arena maps one memory object twice: RW and RX (Android `memfd_create`; Darwin `mach_vm_remap`, because macOS `shm_open` maps `PROT_EXEC` and faults on execution). No arena page ever changes protection. `pl_open` fails with errno if dual views cannot be created.
- **Lock-free readers, one translator mutex.** Between stopped flushes/invalidations, an arena only grows. Translators serialize under a leaf mutex (`pthread_mutex_t`, no syscalls held), emit into unused space, synchronize icache across both views, publish `code_plus1` last with release order, and patch waiting unconditional `B` edges (Arm ARM concurrent modification allows rewriting `B` to `B` while another core executes it; conditional branches never patch in place).
- **Conditional entry `ISB`.** Publishers set the generation counter to an odd value before publication and an even value afterwards. `xl_enter` executes `ISB` only when the task's remembered generation differs or is odd (or after flush/rebind). On core migration, EL1 exception return (`ERET` with `SCTLR_EL1.EOS=1` on Linux, and XNU's arm64 switch/eret path) synchronizes instruction fetch; see [references.md](references.md#platform-contracts).

### Signals, futex, and time

- Each process has 64 signal dispositions. Each process and each task has a pending queue. Each task has its own mask and alternate stack. Synchronous signals (`SIGSEGV`, `SIGBUS`, `SIGILL`, `SIGTRAP`) carry exact guest PC; asynchronous signals wake/kick an unblocking task and deliver a standard Linux aarch64 `siginfo`/`ucontext` frame with `rt_sigreturn` (clearing the exclusive monitor). `rt_sigtimedwait` and `rt_sigsuspend` are supported.
- pi-linux supports the futex operations `WAIT`, `WAKE`, `REQUEUE`, `CMP_REQUEUE`, and the `BITSET` forms.
  - Private (`FUTEX_PRIVATE_FLAG` or private anonymous memory): keyed by `(mm, address)` so fork+COW never strands a waiter.
  - Anonymous `MAP_SHARED`: keyed by `(frame, offset)` with the frame retained while queued.
  - File `MAP_SHARED` (TmpFs, StoreFs, read-only HostFs): keyed by `(device, inode, file offset)` (`kernel/src/mm/futex.rs`, `091b588`) so processes mapping one file meet (`sem_open`, `multiprocessing.Pool`).
  - Robust lists and PI futexes return `ENOSYS`.
- **Time & vDSO.** One timer thread per instance serves `setitimer`/`alarm`, `timerfd`, and refreshes the shared `vvar` clock page every 10 ms while tasks are active. `linux-vdso.so.1` exports `__kernel_clock_gettime`, `__kernel_gettimeofday`, and `__kernel_clock_getres` (`LINUX_2.6.39`) using `CNTVCT_EL0` and a seqlock with single-try syscall fallback. `ITIMER_VIRTUAL`/`PROF` count thread CPU time inside `xl_run` (not syscall service).

### Rejected

- **Single host thread with cooperative guest scheduler.** Blocks pipelines onto one core and forces every host I/O call into an event loop.
- **Per-task code arenas.** Duplicates 22–38 MiB of unmanaged host memory across 8 worker threads and re-translates on every thread start; mm stop and `CODE` CAS are required regardless.
- **Stop-siblings-to-translate.** Puts the mm stop on every block miss.
- **Jump-table indirection on every direct edge (Box64 style).** Adds a load + indirect branch to every hot forward edge.
- **Grace-period TLB invalidation.** Unneeded while suite drain stays under 1% of wall time.
- **Per-pipe locks (option C in [kernel-lock.md](kernel-lock.md)).** High lost-wakeup risk for a narrow workload (`bc` pipes).

---

## 4. The file system

Guest storage cannot map directly onto a host directory. Android apps cannot `chown`, hard-link, or `mknod`, guest uid 0 expects root semantics, Alpine trees are full of absolute symlinks (`/bin/ls -> /bin/busybox`), and macOS APFS is case-insensitive.

- **`StoreFs` (`/`).** Object store in app-private storage: regular file payloads live under `<store>/obj/<xx>/<ino>` (256 fan-out dirs, never-reused inode numbers); all names, directories, modes, owners, times, links, and symlinks live in an in-memory table backed by `<store>/meta/snapshot`, an append-only CRC-framed `<store>/meta/journal`, and `<store>/lock`.
  - **Durability (`ext4 data=ordered`).** Replay stops at the first truncated/bad-CRC record. New files create object before record; extensions write bytes before committing size; shrinks commit size before truncating. Interrupted in-place writes may tear (short objects zero-extended and reported as torn); `tmp + fsync + rename` is atomic. Guest `fsync`/`sync` flushes data before journal; periodic 1 s sync runs on kernel/API entry.
  - **Orphan reclamation (ext4 model).** Unlinking the last name (or renaming over a target) records a durable zero-link orphan in the same journal record. Open descriptions, directory refs, and live/private mappings pin the inode; once unpinned and the unlink is durable, the reaper deletes the object. Recovery cleans any remaining durable orphans.
  - **Clean reopen & bounded close (`meta/clean`).** Clean close seals the journal sequence/length without rewriting the full snapshot unless the journal exceeds 8 MiB (compaction). Ordinary open with a valid seal skips scanning all objects; the first writer durably removes `meta/clean` before mutating any object. Unmarked stores and explicit `pilinux fsck` perform the full audit.
- **VFS mounts.** `/` (`StoreFs`), `/dev` (`DevFs`), `/proc` (`ProcFs`, including `/proc/mounts`, `/proc/self/fd`, `/proc/self/auxv`, `/proc/<pid>/stat` thread count, `/proc/self/status`), `/tmp`, `/run`, `/dev/shm` (`TmpFs`, pool-backed), and read-only `HostFs` mounts. Path walk is iterative (max 40 symlinks); the host never follows guest symlinks. `statfs` reports real host disk space for `StoreFs` and guest pool space for `TmpFs`.
- **HostFs.** Read-only pass-through of a host directory via `openat(..., O_NOFOLLOW)`. Guest mutations return `EROFS`. `PL_MOUNT_NOMODE` projects modes as `0644`/`0755`.
- **Networking & IPC.** Non-blocking host `AF_INET`/`AF_INET6` sockets (Darwin keeps `TCP_CORK` in kernel memory because `TCP_NOPUSH` stalls reused connections by ~5 s; Android passes it through); in-kernel `AF_UNIX` stream/datagram/seqpacket sockets (unnamed pairs, path, abstract, and autobound) with `SCM_RIGHTS` fd passing (`b4087ca`, `6ff4395`), `SO_PEERCRED`, `SO_RCVTIMEO`/`SO_SNDTIMEO`, and `epoll`/`ppoll`/`pselect6`; named FIFOs on `TmpFs` and `StoreFs`, one pipe per inode with Linux's open rendezvous (a blocking open waits for the other side; a nonblocking writer without a reader gets `ENXIO`), usable after `unlink` (`d82b849`, decision D21).
- **Host file access (`pl_file_*`).** Embedders access guest files through the VFS, never by touching `<store>` directly. First install writes BusyBox, `ld-musl`, and the minirootfs tarball via `pl_file_write` and unpacks with guest `busybox tar`.

### Rejected

- **Host tree + metadata side table.** Still requires mediating every path/symlink/hard-link and inherits host FS quirks (APFS case folding).
- **Single block-device image.** Forces writing a full block allocator and data-level crash recovery.
- **SQLite metadata store.** Large dependency and per-op transaction overhead vs a small CRC-framed journal (kept as fallback behind the `Fs` trait).
- **Overlay read-only base layer.** Deferred; guest-tar first install takes ~0.5–1.3 s on S24.

---

## 5. The translator

- **Decoder (`xlat/decode.c`, `xlat/fp-leaves.inc`).** The decoder uses bits 28..21 to index a 256-entry table (about 26 ns/word). It covers the complete Armv8.0-A integer, FP, and AdvSIMD baseline plus AES, PMULL, SHA-1, SHA-2, SHA-512, CRC32, AdvSIMD structure loads/stores, and LSE atomics. Three strategies: **copy** (no spilled GPR, no PC/mem), **remap** (load/store spilled GPRs through scratch), **rewrite** (memory, PC-relative, branch, system). Unknown words emit an `XL_UNDEF` exit (no interpreter fallback).
- **Register map (`xlat/emit.c`, `xlat/entry.S`).** The translator can use 30 host general-purpose registers. It reserves `x18`.
  - `x10` = `Cpu` pointer (TLB at fixed offset); `x11` = guest `SP`; `x12–x15` = scratch.
  - Guest `x0–x9, x16–x17, x19–x24, x29–x30` stay in the same host register; guest `x10–x12, x15` live in host `x25–x28`.
  - Spilled to `Cpu.x[]` (7 registers): guest `x13, x14, x18, x25–x28`.
  - `V0–V31` map 1:1 to host `V0–V31`; NZCV stays in host NZCV inside translated code.
- **Memory and TLB (`xlat/mem.c`, `xlat/mmu.c`).** The translator supports scalar, pair, vector memory, and structure addressing forms spanning up to 64 bytes. It uses a 64-byte buffer for cross-page accesses. Each task has a 256-entry TLB indexed by `(vpn ^ (vpn >> 8)) & 255`.
- **Branches & indirect cache.** Direct branches and in-range conditional branches chain directly inside the 32 MiB arena. Indirect branches (`BR`, `BLR`, `RET`) consult a 512-entry XOR-folded per-task cache (`IC_BITS = 9`, `((pc ^ (pc >> 9)) >> 2) & 511`); on miss, `xl_indirect` probes the primary block-table slot in assembly before falling back to the C dispatcher.
- **Exclusives & atomics.** `LDXR`/`LDAXR` records `(addr, size, value)` in `Cpu`; `STXR`/`STLXR` calls `xl_cas` (a baseline `LDAXR`/`STLXR` loop in `xlat/entry.S`) to compare-and-swap on the host address. `LDAR`/`STLR` and LSE ops check natural alignment and run natively on the translated host address. Ordinary loads/stores inherit host memory ordering and `DMB`/`DSB`/`ISB` are copied.
- **System registers, hints & HWCAPs.** The translator maps `TPIDR_EL0` to `Cpu.tpidr`. It copies accesses to `FPCR`, `FPSR`, `NZCV`, `CNTVCT_EL0`, and `CNTFRQ_EL0`. For `DCZID_EL0` it sets the DZP bit (`16`), which disables `DC ZVA`. For `CTR_EL0` it reports conservative 16-byte strides (`0x80020002`) because Darwin traps raw reads. It emits no-ops for cache maintenance (`IC` and `DC`), PAC hints, BTI, `PRFM`, `PRFUM`, and unimplemented hints. Non-hint PAC and unadvertised system, SVE, SME, FP16, dotprod, and I8MM encodings produce `XL_UNDEF` (`SIGILL`). `AT_HWCAP` (`xlat/caps.c`) intersects tested classes (`FP, ASIMD, AES, PMULL, SHA1, SHA2, SHA512, CRC32, ATOMICS`) with host capabilities on both macOS and Android.

---

## 6. Testing

Each of the five test layers uses an independent reference. The clean-room rule excludes a second emulator as the reference:

- **T1 (Single instructions vs host CPU).** Random encodings and state run natively (in a child process, excluding `x18`) and through `xlat` as a one-instruction block; registers, flags, and memory must match. Runs on Mac (`make check`), 16 KiB emulator, and S24.
- **T2 (Guest fixtures).** Static/dynamic guest tests for faults, alignment, COW, signals, pipes, threads, futexes, code invalidation, `AF_UNIX`/`SCM_RIGHTS`, vDSO, and shared mappings, compared against native runs on the Alpine VM or S24.
- **T3 (Kernel unit & model tests).** Deterministic Rust tests (`cargo test`) driving syscalls, faults, leases, waker, and randomized StoreFs/TmpFs write+truncate+journal-cut models without timing or translator threads.
- **T4 (Real workloads vs native Alpine VM / S24).** Byte-identical outputs, exit statuses, and normalized tree hashes for BusyBox suite, scoped musl `libc-test`, CPython 3.14 suite, `apk`, git, curl, Node/npm, Go, and Rust/Cargo.
- **T5 (Robustness).** Decoder fuzzing, ThreadSanitizer on `xlat/` C code, 10-minute 8-thread stress and fault-race stress with `PL_CHECK_POOL=1`, host `SIGKILL` + `pilinux fsck` trials, and 100 install/uninstall cycles staying flat.

---

## 7. Embedding and hosting

The C ABI in [`include/pilinux.h`](../include/pilinux.h) provides `pl_open`/`pl_close`, `pl_spawn`/`pl_wait`/`pl_kill`, and `pl_file_*` VFS calls. Standard streams are caller-supplied host fds (blocking/back-pressure handled by OS pipes); the library creates its own threads and never calls back into the JVM. For the Android JNI wrapper (`libpilinux_embed.so`), release artifact, and staged first install see [embedding.md](embedding.md).

### Containment and `:linux` service hosting

- **In-process containment.** Guest bugs become guest signals (P1/P3); Rust panics are caught by `catch_unwind` and mark the instance `PL_E_FAILED` (recoverable by close + reopen). Opt-in `PL_FAULT_GUARD` catches synchronous `SIGSEGV`/`SIGBUS`/`SIGILL`/`SIGTRAP` inside our arenas/stubs on registered worker threads and converts them to `PL_E_FAILED` (cannot catch a wild store that lands in valid host memory outside the pool).
- **pi-mobile hosting policy.** [Decision D26](decisions.md#active-decisions) supersedes D2 for foreground runs. It calls for using the app's main process (`top-app`) while the app is visible and the screen is on, and keeping `:linux` for background and screen-off runs. The embedding library does not choose the process. In the [S24 comparison](results.md#performance-directions-on-the-s24-native-baseline-and-spikes-2026-11-30), the tested workloads took 28–47% less time in the visible main process, but an unguarded translator fault there can kill the app.
- **Separate `:linux` service.** The manifest declares `:linux` as a separate process. An unguarded translator fault or an Android OOM kill while the service is using up to `ram_bytes` of guest memory kills that process rather than the main UI/WebView process.
  - Decision D16 calls for foreground-service state and a partial wake lock while a command or guest process runs in `:linux`. Without a wake lock, the phone can suspend mid-command. After a run, Android's LMK can kill cached `:linux` within seconds under normal phone load, so apps cannot assume a 5-minute idle lifetime.
  - The Step 3 test app measured +14–16 MiB PSS and dispatch overhead of +10.6 ms warm and +67 ms cold. In the S24 foreground-service comparison, cpuset scheduling put `:linux` primarily on small cores, and a cold `go build` took about 1.6× as long as in the visible main process. See [results.md](results.md#android-hosting-and-s24).
- **Rejected embedding interfaces.** Output callbacks (would attach guest threads to JVM and stall on UI consumers), pull-only read APIs (discard OS pipe back-pressure and CLI fd passthrough), direct host reads of `<store>`, and host `fork()`.

---

## 8. Known deviations from Linux

Audited against the codebase (2026-11-29). For broader workload/syscall boundaries see [boundary.md](boundary.md).

- The address space has a deterministic layout without ASLR and a fixed 39-bit user virtual address range. The kernel reserves a fixed 8 MiB main stack VMA up front rather than growing it dynamically.
- **Exclusives.** `STXR`/`STLXR` compare by value (`xl_cas`), so an ABA change between `LDXR` and `STXR` succeeds. 128-bit exclusive pairs (`LDXP`/`STXP`) are unsupported (`SIGILL`).
- **Unaligned SP.** Using an unaligned `SP` as a memory base does not raise `SIGBUS` (natural alignment is checked for instruction fetches and ordered/exclusive/LSE atomics).
- **Private file mappings.** Existing `MAP_PRIVATE` mappings keep their cached snapshot pages across subsequent file `write()` and `truncate()` calls.
- **Shared mappings.**
  - `PROT_EXEC` is rejected (`EINVAL`) on all `MAP_SHARED` mappings (anonymous and file-backed).
  - Writable file `MAP_SHARED` is supported only on `TmpFs` (`/tmp`, `/dev/shm`, `memfd`) from `O_RDWR`; `StoreFs` and `HostFs` shared mappings are read-only (`EINVAL` on `PROT_WRITE`).
  - After a file shrinks, a shared page wholly beyond the new EOF that an address space had *already touched* reads as zeros instead of raising `SIGBUS`; an untouched page raises `SIGBUS` as on Linux (decision D13).
  - Read-only shared `HostFs` mappings use the lazy snapshot cache: host edits may appear on first fault of an untouched page but never update a resident frame.
  - Mapped clean file pages are never evicted under pool pressure; exhausting `ram_bytes` kills the faulting process (`SIGKILL`).
- **Self-modifying code.** A store into the page holding the storing instruction takes immediate effect via `xl_cpu_step` without requiring guest `DC`/`IC`/`ISB` maintenance.
- **Permissions and credentials.** Guest UID/GID and supplementary groups are stored and reported, but file operations grant root-level access regardless of mode bits.
- **Filesystems & mounts.** `HostFs` mounts are read-only (`EROFS` on writes; `PL_MOUNT_NOMODE` projects `0644`/`0755`). Extended attributes return `EOPNOTSUPP`. `StoreFs` reports `st_blocks` from logical size rather than sparse host allocation.
- **Omitted Linux subsystems.** No terminals/PTYs or job control, no core dumps, no `ptrace`, no namespaces/cgroups, no SysV IPC, no robust/PI futexes, and no `AF_NETLINK` routing replies.
- **Minor syscall subsets.** `readv` may return after the first non-empty iovec; `ITIMER_PROF` excludes syscall service time; `ppoll`/`pselect6`/`epoll` waits mixing host descriptors with virtual ones poll host readiness on a bounded 2 ms interval; `fallocate` supports mode 0 only (no `FALLOC_FL_KEEP_SIZE`).
