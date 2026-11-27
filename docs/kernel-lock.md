# The kernel lock on the S24: who holds it, who waits, and how to cut the wait

**Design of 2026-11-27; B approved and built the same day, measured on the Mac ([Step 2](#step-2-b-built-measured-on-the-mac)) and on the S24 ([Step 3](#step-3-b-on-the-s24)): the lock wait of a cold Go build or test halves on the phone (−47 to −51%).** After narrow waiters ([kernel-wakeups.md](kernel-wakeups.md#on-the-s24)), a cold `go build` on the phone still spends 11–16% of its sampled wall waiting for the kernel lock, `go test` 15–17%, and the `bc` pipeline 26–30% (the higher figures are the runs below, with every hold timed). The hold-time profile (`7dd8e3a`) shows that in Go the waiting is not done by syscalls: **two thirds of it is page faults** of translated code, which take the one kernel lock for a few microseconds of work and queue behind everything else every process is doing. The `bc` pipeline is the other shape: three processes handing bytes across two pipes, all of it pipe I/O under the one lock.

The recommendation (§4) is a per-address-space lock with a fault fast path that never takes the kernel lock, measured first by one cheap counter. Expected: 9–17 s of the 29 s of lock wait in a 179 s `go build`, 5–9% of its wall time.

## 1. Measured on the phone

One profiled run each, the build of `33bbb3c` (narrow waiters) plus `7dd8e3a` (hold times), `:linux` as a foreground service, nothing shown, nobody using the phone (the driver checked every 20 s), on battery, screen off. Evidence: `build/s24/step8.XnfjLY` (`go build`), `step8.3PZ8y5` (`go test`), `bc.ZoPyOE` (`bc`); summaries in `build/kernel-lock/s24-holds/` from `scripts/s24-lock-summary.py`.

| S24, 2026-11-27 | `go build`, cold | `go test`, cold | `bc` pipeline, full bound |
| --- | ---: | ---: | ---: |
| Sampled wall | 180.1 s | 210.2 s | 339.5 s (awake; the phone also slept 112 s, see below) |
| Translated code / translation | 110.8 / 12.8 s | 126.0 / 16.5 s | 139.9 / 0.1 s |
| **Waiting for the kernel lock** | **29.3 s (16%)** | **34.2 s (16%)** | **101.0 s (30%)** |
| Other kernel work | 5.0 s | 5.9 s | 74.4 s |
| Lock held, summed over holds | 30.6 s (17% of wall) | 46.4 s (22%) | 143.0 s (42%) |
| Contended waits, summed over tasks | 194.6 task-s | 216.9 task-s | 219.9 task-s |
| Holds: median / 99th percentile / 99.9th | < 4 µs / < 131 µs / < 524 µs | < 4 / < 131 / < 524 µs | < 2 / < 33 / < 131 µs |
| Held time in holds over 1 ms | 49% | 45% | 20% |
| Futile wake-ups | 94,977 | 153,154 | 28 |

Times are the profile's sampled wall: each millisecond is split among the workers that are not parked. On the phone, removing sampled lock wait has so far removed about the same wall time (narrow waiters: −29 s of lock wait, −28 s of `go build` wall; on the Mac −2.8 s and −2.8 s), so the sampled numbers below are read as seconds of wall at stake.

### Who waits

Every contended acquisition is charged to what the waiter came in for; the sampled wall of waiting is split the same way.

| Sampled lock wait, by what the waiter came for | `go build` | `go test` | `bc` |
| --- | ---: | ---: | ---: |
| Page faults of translated code (write / execute / read) | **18.7 s (64%)**: 12.8 / 3.4 / 2.5 | **21.9 s (64%)**: 14.9 / 3.9 / 3.1 | 0.0 |
| Kicked out of translated code (`poll` exit: a stop, a signal, a lease hand-over) | 3.3 s | 2.2 s | 0.0 |
| `futex`, `nanosleep`, `rt_sigreturn`, `epoll_pwait`, `tgkill` and other thread and time calls | 4.4 s | 6.0 s | 0.0 |
| Descriptor I/O (`read`, `write`, `fcntl`, `close`, `openat`, …) | 2.5 s | 3.8 s | **101.0 s**: `writev` 72.4, `read` 28.6 |
| Process life (`execve`, `clone`, exit, `wait4`) | 0.1 s | 0.1 s | 0.0 |

The Mac shows the same shape at a smaller scale: of 2.3 s of lock wait in its cold `go build`, faults are 1.7 s (75%).

### Who holds, and for how long

| `go build` on the S24 | Holds | Held | Mean | 99th pct. | Longest | Others' waits begun during these holds |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `execve` | 324 | 4.31 s | 13.3 ms | < 67 ms | 88 ms | 14.4 task-s |
| task exit (the hold that ends a task) | 1,433 | 3.82 s | 2.7 ms | < 67 ms | 46 ms | 14.5 |
| `read` | 25,616 | 3.22 s | 126 µs | < 2.1 ms | 21 ms | 16.9 |
| write fault | 1,135,376 | 3.09 s | 2.7 µs | < 16 µs | 4.2 ms | 22.5 |
| `nanosleep` | 205,224 | 2.82 s | 13.7 µs | < 33 µs | 44 ms | 17.2 |
| `openat` | 12,733 | 1.86 s | 146 µs | < 8.4 ms | 22 ms | 9.0 |
| `futex` | 113,567 | 1.55 s | 13.6 µs | < 131 µs | 8.6 ms | 17.2 |
| read fault | 360,962 | 1.43 s | 4.0 µs | < 16 µs | 171 ms | 7.0 |
| `epoll_pwait` | 119,501 | 1.27 s | 10.6 µs | < 66 µs | 84 ms | 11.6 |
| `tgkill` | 39,624 | 1.23 s | 31 µs | < 262 µs | 3.7 ms | 23.8 |
| `write` | 26,643 | 1.20 s | 45 µs | < 262 µs | 13 ms | 6.2 |

By group, `go build` / `go test`:

| Group | Share of held time | Share of others' waits begun during it | Share of the sampled wait as waiter |
| --- | ---: | ---: | ---: |
| Process life: `execve`, task exit, `clone`, `exit_group`, `wait4` | 29% / 33% | 18% / 25% | 0% / 0% |
| Descriptor and file I/O | 27% / 24% | 23% / 20% | 9% / 11% |
| Thread and time calls, `poll` exits, signals | 26% / 27% | 41% / 40% | 26% / 24% |
| Memory: faults, `mmap`, `munmap`, `mprotect` | 18% / 16% | 18% / 15% | **65% / 65%** |

`go test` has the same order: task exit 7.33 s (2.8 ms mean), `execve` 6.57 s (10.8 ms), write faults 4.73 s (1.7 M holds of 2.8 µs), `read` 4.64 s.

In the `bc` pipeline, `writev` holds the lock 100.4 s (13.8 M holds, 7.3 µs mean) and `read` 40.2 s (10.0 M, 4.0 µs). The embedding API's own waiter (`Proc::wait`) was woken 4.0 M times and held the lock 2.1 s: it waits on the shared condition variable, which every pipe event wakes.

### What this says

1. **The wait in Go is the faults, not the syscalls.** A fault holds the lock for 2–4 µs, but there are 1.7–2.5 M of them per build, from every thread of every process, and each one queues behind whatever any other process holds: an `execve` of 13 ms, a task exit of 3 ms, a file `read` of 0.1–20 ms. Faults are 16–18% of the held time and 64% of the waiting.
2. **Holds are 4 to 10 times longer on the phone than on the Mac** for the same work: write fault 2.7 against 0.7 µs, `execve` 13.3 against 1.6 ms, task exit 2.7 against 0.26 ms, `read` 126 against 27 µs. The S24's cores are slower, and `:linux` gets about a quarter of the throughput of the visible app ([s24-results.md](s24-results.md#scheduling-of-the-two-processes)); a holder that loses its core keeps the lock.
3. **Holds of 40–170 ms in calls that do microseconds of work** (`nanosleep` 44 ms, `epoll_pwait` 84 ms, a read fault 171 ms) come from two causes the profile cannot tell apart: preemption of the holder, and the once-a-second store sync or checkpoint (`Kernel::maintain_store`), which runs inside whichever syscall of the I/O layer (descriptors, time, `epoll`, …) comes first after the second has passed.
4. **What makes `execve` and task exit long** is not split out by the profile. In the code, under the lock: `execve` reads the ELF and interpreter through the store, builds the new image and page tables, snapshots the old code arena for the idle cache, faults in every saved translated page on reuse, and drops the old address space; task exit snapshots the arena, drops the address space (every frame back to the pool) and closes descriptors.
5. **In `bc` the lock is busy with real work**: 28 futile wake-ups in all. Three single-threaded processes meet at two pipes; every byte moved is a `writev` and a `read` under the one lock, and the pipe copies byte by byte (`VecDeque` iteration).

### The phone slept during the `bc` run

The `bc` run took 450.1 s by `SystemClock.elapsedRealtimeNanos` (which counts deep sleep) and 337.8 s by the guest's own wait (which does not). With the charger out and the screen off the phone suspended for about 112 s while `:linux` was a foreground service: the test app holds no wake lock (the hosting decision of 2026-11-20 says `:linux` should hold a partial one). The Go runs did not sleep (run and wait agree to 2 ms). All times in this page are awake times.

## 2. Three ways to cut the wait

The lease protocol, the retry-the-syscall model and narrow waiters stay in all three. The kernel lock remains for the process table, signals, descriptors and the store; what changes is what else needs it.

### A. Keep one lock, move the long work out from under it

Leave every subsystem under the kernel lock and shorten the holds over 1 ms, which are about half of the held time in Go:

- **A1. Drop address spaces after the unlock.** Task exit and `execve` remove the `Space` from `Spaces` under the lock as today, but hand it to the releasing thread, which drops it (frames back to the pool, the arena unmapped) after the guard is released. The pool already has its own lock.
- **A2. Snapshot the code arena for the idle cache outside the lock.** The snapshot reads only the arena, which the exiting task owns alone at that point (`exclusive_arena`).
- **A3. Store sync off the guest's path.** Append the journal under the lock and run the flush to disk (the slow part) on the timer worker, without the lock, ordered before the next checkpoint.
- **A4. Copy pipe bytes in bulk** (two slices of the `VecDeque` instead of a byte loop) and park the API's `Proc::wait` narrow, on its own completion. Both are small and independent of any split; A4 already stands in [kernel-wakeups.md](kernel-wakeups.md#not-in-this-design) as its own change.

| | |
| --- | --- |
| Cost | Four small commits. No new lock, no change to who may touch what. |
| Gain, estimated | Process life is 29% / 33% of the held time and 18% / 25% of the waits others begin during a hold. If A1 and A2 take half of the `execve` and exit holds out, about a tenth of the lock wait goes: **about 3 s of 29 s in `go build`, 4 s of 34 s in `go test` (1–2% of wall)**. Unknown until the two holds are split by step (see §4, step 1). A4 for `bc`: unknown; the holds are 4–7 µs and the copy is part of each. |
| Risks | A1: a frame freed after the unlock is briefly not in the pool, so an allocation that finds the pool empty must first drain pending drops before it reports out of memory, and `close` must drain before the pool audit. A3: durability ordering of the store: a checkpoint must not overtake an unflushed journal; a crash between append and flush must recover as today. |
| Proven by | The 100 install and uninstall cycles (flat store and pool), the ten-minute stress with the pool audit, the kill tests and `fsck` for A3, `make check`. |

What it cannot do: the faults keep queueing behind every other process. Shorter holds shorten each wait, but 1.7 M faults still take the one lock.

### B. A lock per address space, and faults that do not take the kernel lock

**Split memory from the kernel**, the way Linux lets a page fault take only the lock of the faulting area and fall back to the whole-address-space lock when that fails (`lock_vma_under_rcu`, [Process addresses](https://docs.kernel.org/mm/process_addrs.html)), and the way gVisor's `MemoryManager` keeps its own mapping and page-mapping locks, separate from the task set's lock, in one documented order (`pkg/sentry/mm/mm.go`, Apache-2.0). Both are cited in [references.md](references.md); nothing is copied.

1. `Space` keeps its `Mm` behind its own mutex. **Lock order: kernel lock, then a space lock, then the pool and the file backings** (both already have their own locks). Nothing takes the kernel lock while holding a space lock.
2. Every kernel path that touches an address space while a sibling may run (syscalls that copy to or from guest memory, `mmap` without a stop, signal delivery) takes the space lock inside the kernel lock, for the duration of the access.
3. **The fast path.** A translated-code fault exit first takes only its space lock and handles the fault there if all of these hold:
   - the task has no kick pending (no stop, signal, exit or lease hand-over is waiting for it);
   - `fault_needs_stop` is false: a fresh anonymous page, or a read or execute permission the page table entry only lacks (the faults that already today leave siblings running, [design-notes.md](design-notes.md)); file pages and copy-on-write keep their stop;
   - `Mm::fault` succeeds and its `Change` needs no code invalidation;
   - no memory or translation trace is recording.
   Otherwise it releases the space lock and takes the locked path exactly as today, which redoes the fault, stops siblings if needed, and delivers `SIGSEGV` or `SIGBUS`.
4. **The task keeps its run lease across the fast path**, as it does while it runs translated code: to the lease protocol a fast-path fault is part of running. A stopper that kicks it waits for it as for any runner; the task checks the kick once more before it returns to translated code and takes the locked path if one arrived. So no fast path runs during a stop, and a stop needs no new wake-up.
5. Process CPU timers: the elapsed CPU time of a fast-path round trip is added to the thread's own counter and charged at the next locked exit.

| | |
| --- | --- |
| Cost | A medium structural change: `Mm` behind a lock (every `k.spaces[id].mm` access in the syscall layer goes through a guard), the fast path in the task loop, a lock-order check in debug builds. About the size of narrow waiters. |
| Gain, estimated | Faults are 18.7 s of the 29.3 s of lock wait in `go build` and 21.9 of 34.2 s in `go test`. After B a fault waits only for its own space lock: its own process's faults (2–4 µs) and the parts of its own process's syscalls that touch memory, no longer for other processes' `execve`, exits, file reads or store syncs. Holders that are faults began 15–18% of all waits; if at least half and at most nine tenths of the fault waits go, **9–17 s off `go build` (5–9% of its 179 s) and 11–20 s off `go test` (5–10% of 209 s)**. The exact share is measured before building (§4, step 1). Nothing for `bc`. |
| Risks | **Lock order**: a path that takes the kernel lock under a space lock deadlocks; the rule is one direction and checked. **The lease protocol**: today holding the kernel lock also excludes new leases ([space.rs](../kernel/src/task/space.rs), `revoke`); the fast path is safe only because it runs inside a lease it already holds and never takes one. **Lost wake-ups**: none new, since the fast path neither parks nor wakes anybody; it must not touch the waker. **Concurrent changes to one `Mm`**: an `mmap` or `munmap` of a sibling that runs without a stop now meets a fast-path fault on the space lock instead of on the kernel lock; the operations that today need a stop still get one. |
| Proven by | The ten-minute eight-thread stress with the pool audit (faults against concurrent `mmap`/`munmap`, `fork`/`wait`, checked increments), the dual-view `B` patch stress, T1, the BusyBox suite and the Go build and test against the VM. New: a targeted stress of threads touching fresh pages while a sibling maps, unmaps, `mprotect`s, forks and execs over the same ranges (no lost store, `SIGSEGV` exactly on unmapped pages, pool audit consistent), and a stop race with a test hook that holds a fast-path fault inside the space lock while a sibling starts a stop (the stop must wait, the `Mm` must not change before the drain). Counters: fast-path faults against fallbacks; fault waits on the kernel lock should fall to near zero. |

### C. A lock per pipe

**Split descriptors**: a `read` or `write` on a pipe takes that pipe's lock (and the space lock for the copy), not the kernel lock; everything that changes descriptor tables, `poll`/`epoll` registration and the store stays under the kernel lock.

| | |
| --- | --- |
| Cost | Large. The waker is built on the kernel mutex: a pipe event that is signalled without that lock can race with a reader that is about to park on it, so pipe waiters need a condition variable on the pipe's own lock, and `poll`, `select` and `epoll` must still see pipe readiness. Close, `dup3`, `splice` and `sendfile` through a pipe cross both locks. |
| Gain, estimated | `bc` only: its 101 s of lock wait are all pipe I/O. With one lock per pipe the first `bc` and `md5sum` no longer meet; the middle `bc` still meets both. Perhaps half of the 101 s, not measured. Go: at most its descriptor share, 2.5–3.8 s. |
| Risks | Lost wake-ups, the hardest class to test: exactly what narrow waiters were careful to avoid by keeping every notifier under one lock. Lock order between two pipes (`splice`, a process that writes one and reads another). |
| Proven by | The waker tests, a new pipe stress (many readers and writers, `poll`/`epoll` on pipes, closes racing reads), the BusyBox suite, the `bc` digest. |

**Not proposed: syscalls without the kernel lock under the run lease** (the open question U2 of [kernel-wakeups.md](kernel-wakeups.md#open-questions)). Every syscall that reaches shared state (descriptors shared across `fork`, the process table, futexes in shared memory, the store) would need its own lock anyway; it is C and B together without their boundaries.

## 3. Comparison

| | A: one lock, shorter holds | B: lock per address space | C: lock per pipe |
| --- | --- | --- | --- |
| Lock wait it addresses in Go | the 18–25% begun during process-life holds | the 64% that faults wait | the 9–11% that descriptor calls wait |
| Expected `go build` / `go test` | about −3 / −4 s | **−9 to −17 / −11 to −20 s** | at most −2.5 / −3.8 s |
| Expected `bc` | small (bulk copy) | none | up to half of 101 s |
| Structural risk | low | medium: lock order, leases | high: wake-ups |

## 4. Recommendation

1. **Measure the share first (one commit, profile only).** Record for each contended fault wait whether the holder was in the same address space, and split the `execve` and task-exit holds by step (load, arena snapshot, address-space drop). One Mac run and one S24 `go build`. If fewer than half of the fault waits are behind other processes, B's gain is under 9 s and A1 and A2 come first instead.
2. **Build B**, the per-address-space lock with the fault fast path, behind the proof in §2. **Expected: `go build` 179 → 162–170 s, `go test` 209 → 189–198 s on the S24**, and the lock-wait share, as measured here with the hold timers, from 16% to 8–12%.
3. Then **A1, A2 and A4** as small commits, each measured: they also shorten what the fast path still waits for.
4. **C only if** the `bc` pipeline (shell pipelines in general) becomes a goal workload and its lock wait stays above about a quarter after A4.

Translated code remains the largest cost in all three workloads (60–62% of Go's sampled wall, 41% of `bc`'s); B is worth doing because it is the largest kernel-side cost left and the one a contained change reaches.

### Step 1, measured on the Mac (2026-11-27)

The user approved B on this condition. Profile of `HEAD` with the step-1 counters (`fault_wait_*`, `lock_step_*`), cold `go build` and `go test` at 889 MiB, two runs each (`build/kernel-lock/step1-mac/`). The phone was not lent; the S24 runs it with B.

| Mac | `go build` (29.6, 30.4 s) | `go test` (34.5, 34.6 s) |
| --- | ---: | ---: |
| Contended fault waits behind a holder in **another** address space | **87%, 84%** (9.98, 11.19 task-s) | **85%, 85%** (13.56, 14.34 task-s) |
| … in the same address space | 13%, 15% | 14%, 14% |
| … behind a holder outside any task (API, timer) | 1% | 1% |
| `execve` steps: load / arena cache / switch / reuse / old-space drop | 0.47 / 0.00 / 0.00 / 0.02 / 0.00 s of 264 calls | 0.69 / 0.01 / 0.00 / 0.07 / 0.00 s of 480 |
| task-exit steps: arena snapshot / space drop / descriptors | 0.15 / 0.16 / 0.00 s | 0.35 / 0.19 / 0.00 s |

- **More than half of the fault waits are behind other processes, so B is built** (step 2). If B removed all of them, about 85% of the faults' lock wait would go; the estimate of §2 B used 50–90%.
- `execve` is almost all loading the new image (the ELF read through the store and the page tables); the old address space is not dropped there in Go, because Go starts children with `vfork`-style clones whose parent keeps it. Task exit splits between the arena snapshot for the idle cache (A2) and dropping the address space (A1). These are the numbers A1 and A2 would start from.

### Step 2: B built, measured on the Mac

Four commits: the address space's own lock (`a5147c4`, `task/mmlock.rs`), faults without the kernel lock (`d6433e6`, `task/fastfault.rs`, `Mm::fault_alone`), the race test (`8a01969`, `tests/fault-race.c`), and the wake lock in the test app (`628242f`). Built as §2 B says, with two details settled while building:

- **Lock order is enforced, not only documented.** Taking the kernel lock, or a second address space's lock, while holding one panics (and fails the instance) instead of deadlocking. A kernel-path guard borrows the kernel guard, so the compiler refuses one that would live across a condition-variable wait.
- **A kick during a fast fault needs no new check.** `xl_run` tests the kick flag before anything else, so a task kicked while it handled a fault leaves at once for the locked path.

Mac, Apple M4, cold builds at 889 MiB, the same frozen runner with `PL_FAULT_FAST=0` (off) and without (on), alternating off-on, on-off, off-on (`build/kernel-lock/b-ab/`):

| Mac | Off | On | Change |
| --- | ---: | ---: | ---: |
| `go build`, quiet, three runs | 29.25, 29.15, 29.07 s | 28.12, 28.24, 27.82 s | **−3.5%** (medians) |
| `go test`, quiet, three runs | 34.45, 33.83, 33.69 s | 31.76, 32.17, 32.52 s | **−4.9%** |
| `go build`, profiled: sampled lock wait | 2.2 s of 29.5 (7.5%) | 0.8 s of 28.0 (3.0%) | −64% |
| `go test`, profiled: sampled lock wait | 3.5 s of 34.8 (10.0%) | 1.3 s of 32.1 (4.2%) | −63% |
| Contended waits summed, `go build` / `go test` | 15.4 / 22.7 task-s | 5.2 / 8.2 task-s | −66% / −64% |
| Faults taken without the kernel lock, `go build` / `go test` | — | 1,552,490 of 1,683,416 / 2,319,105 of 2,533,395 | 92% / 92% |
| Sampled wait of faults for the kernel lock, `go build` | 1.6 s | 0.1 s | |

Regression gates on this build (`build/kernel-lock/b-gates.log`):

| Gate | Result |
| --- | --- |
| `make check` | pass, 73 Rust tests; includes `fault-race` for 4 s with the pool audit and for 2 s with every fast fault holding the address space's lock 0.5 ms (a stop then waited up to 4.7 ms for one) |
| `cargo build`, `go build`, `go test` at 889 MiB against the VM | exit 0 on both sides, same output |
| BusyBox test suite against the VM | the same 13 unique failures; guest 102.14 s, native 32.87 s, 3.11× (3.07× at the narrow-waiter gates) |
| Scoped libc-test | 266 cases, 12 failures natively and 12 on pi-linux |
| Step 7 with the seven-module Python suite | guest tree equal to native (`cmp`); 1,183 tests, 117 skips, `SUCCESS` on both sides; offline `apk add` 1.12 s against 0.36 s natively (3.11×) |
| Ten-minute eight-thread stress with the pool audit | exit 0: 4,729,086,464 checked increments, 18,472,994 map/unmap rounds, 577,286 fork/wait pairs (4,757,485,568 at the narrow-waiter gates); pool references consistent |
| Fault race, 300 s, with the pool audit | exit 0: 200,743,147 checked writes, 2,164,113 remaps, 336,191 forks and vfork-execs; pool references consistent |
| Fault race, 60 s, every fast fault holding the address space's lock 0.5 ms | exit 0: 27,766,726 writes, 9,223 remaps, 3,891 forks and execs |

On the Mac the whole lock wait was 2–3.5 s, so B can take at most that; it took about two thirds, as step 1 predicted.

### Step 3: B on the S24

2026-11-27, 14:43–15:56. `:linux` as a foreground service, nothing shown, the phone on the charger (89–100%, 34.7–41.9 °C; it warmed through the session). Two builds alternated before-after, after-before, before-after:

- before: `build/s24/b-before.apk`, `bc1552c` (wake lock, step-1 counters, no B; built by the lead, re-signed with this tree's test key, same library and classes)
- after: `build/s24/b-after.apk`, `ab90712` (B)

Every run profiled. Four runs that the user overlapped were marked and repeated (`build/s24/b.log`); the table has the clean runs only, three per cell. Run and wait times agree to 0.1 s in every run: the phone did not sleep.

| S24 | Before | After (B) | Change |
| --- | ---: | ---: | ---: |
| `go build` cold, wall | 164.2, 149.6, 157.4 s | 150.5, 201.1, 145.1 s | median 157.4 → 150.5 s (−4%) |
| sampled lock wait | 21.2, 19.6, 20.9 s | 10.2, 14.5, 9.6 s | **median 20.9 → 10.2 s (−51%)** |
| share of the sampled wall | 12.8, 13.0, 13.2% | 6.7, 7.2, 6.6% | |
| `go test` cold, wall | 214.6, 192.9, 187.1 s | 190.5, 228.1, 191.9 s | median 192.9 → 191.9 s (−1%) |
| sampled lock wait | 34.5, 32.9, 32.2 s | 16.5, 22.3, 17.6 s | **median 32.9 → 17.6 s (−47%)** |
| share of the sampled wall | 16.1, 17.0, 17.1% | 8.6, 9.8, 9.2% | |
| contended waits summed, `go build` / `go test` (medians) | 137.4 / 208.1 task-s | 62.2 / 110.8 task-s | −55% / −47% |
| faults taken without the kernel lock | — | 1.56 M of 1.69 M / 2.33 M of 2.55 M (92%) | |
| sampled lock wait of the faults, first round | 13.9 s / 22.1 s | 0.5 s / 1.2 s | |

- **The lock wait halves, as on the Mac (−64%).** It came off the 9–17 s estimated in §4 for `go build`: 10.7 s of 20.9. The baseline this afternoon was 21 s, not the 29 s of the hold-timer runs, so the result is at the low end in seconds and in the middle as a share.
- **The wall times do not show it cleanly.** The phone's own speed moved more than B did: translated code alone took 94–150 s across these runs, and the round-2 after run of each workload was 23–40 s slower in translated code than the other two after runs. Taking translated code out of each run, what is left (lock, other kernel work, translation, dispatch) has a median of 59.6 → 47.9 s for `go build` (−12 s) and 78.6 → 68.3 s for `go test` (−10 s).
- **What waits now** in the after runs: `poll` exits (a task kicked out of translated code: 1.8 / 3.0 s), `futex` (1.4 / 2.4 s), `nanosleep`, `rt_sigreturn`, `fcntl`; faults are under 1.3 s.
- **The wake lock works.** The `bc` run at the end (after build, full bound) held `pi-linux:linux` for 4 min 45 s (`dumpsys power`) and its run and wait times agree (285.1 s); the user touched the phone 230 s into it, so its time is not comparable. Its lock wait share is 27%, as before B: B does nothing for pipes.

Evidence: `build/s24/step8.*` named in `build/s24/b.log`, summaries in `build/kernel-lock/s24-b/`.

### Step 4: A1 and A2 on the Mac

Approved after step 3, Mac only. Each its own commit, each against the frozen runner of the step before (alternating, profiled; `build/kernel-lock/a1-ab2.log`, `a2-gates.log`, `a2-ab2.log`). The Mac was loaded during parts of these runs (Spotlight, load average up to 19); the hold times moved consistently even then, the wall times did not move beyond noise.

- **A1 (`2687790`): an exiting task's address space is dropped after the unlock.** The last task of a space takes it out of `Spaces` under the lock, drops it (frames back to the pool, which has its own lock) with the lock released, and publishes the exit in a second short hold, so `wait4` and `close` never see an exit whose memory is still held (Linux too releases the mm before notifying the parent). The old space of an `execve` is still dropped under the lock: in a Go build that is under 1 ms in all (step 1).
- **A2 (`1fe86a5`): its code arena is counted and snapshotted for the idle cache in the same unlocked window.** Nobody else can reach an arena its last task has left. The second hold adds the counts and puts the arena into the idle cache unless the instance is closing; an arena not kept is dropped after the final unlock.

| Mac, cold builds at 889 MiB | B | A1 | A2 |
| --- | ---: | ---: | ---: |
| Task-exit hold, `go build` | 0.43–0.45 s | 0.24–0.26 s | 0.07–0.09 s |
| Task-exit hold, `go test` | 0.74–0.82 s | 0.55–0.56 s | 0.18–0.19 s |
| Sampled lock wait, `go build` | 0.9–1.0 s | 0.7–0.8 s | 0.7–0.9 s |
| Wall, quiet medians, `go build` / `go test` | 28.2 / 32.5 s | 28.0 / 32.1 s | 28.2 / 32.6 s |

The task-exit hold of a Go build is down by about four fifths; the wall time on the Mac does not show it (the lock wait there is under a second). On the phone the exit holds were 2.7 ms each, ten times the Mac's (§1), so the share there should be larger; not measured on the S24.

Gates for each, on the Mac: `make check`; `cargo build`, `go build`, `go test` against the VM with the same output; the ten-minute stress with the pool audit; a 60 s fault race; **100 install/uninstall cycles flat** (702 retained frames, 122 objects, 36,601,080 payload bytes; `scripts/check-cycles-mac.sh`, new); for A2 also Step 7 with the Python suite (the idle-cache snapshot and the reuse attempt as before).

## 5. Open questions

| | Question | Default |
| --- | --- | --- |
| U1 | Approve B, preceded by the measurement of §4 step 1? | Approved 2026-11-27; step 1 found 84–87% of fault waits behind other processes; B built and gated on the Mac; on the S24 the Go lock wait halves (step 3). |
| U2 | The test app holds no wake lock, and on battery with the screen off the phone slept 112 s inside a 450 s `bc` run. The hosting decision gives `:linux` a partial wake lock. Add it to the test app before the next S24 session? | Approved; built (`628242f`); on the S24 it held the lock through a whole `bc` run and the phone did not sleep. |
| U3 | Holds are 4–10× the Mac's on the phone; part may be a holder losing its core. Measure the same run in the visible app process (the `sched` phase of the driver) to separate core speed from scheduling? | Measured 2026-11-27 ([s24-results.md](s24-results.md#the-same-cold-go-build-in-both-hosts-u3-2026-11-27)): the same `go build` takes 105 s in the visible app process and 165 s in `:linux` (medians); `:linux` threads run mostly on the small cores. The phone's long holds are largely its scheduling of `:linux`. |
| U4 | Is the `bc` pipeline a goal workload that justifies C? | No C (user, 2026-11-27); A4 later. |
