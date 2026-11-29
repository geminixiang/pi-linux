# Kernel locking and narrow waiters

Design and measurements for cutting kernel-lock contention on the S24 without giving up the single-lock retry-the-syscall model for shared kernel state.

## 1. Narrow waiters (`kernel/src/task/waker.rs`, built 2026-11-23)

Before narrow waiters, every parked task slept on one global condition variable (`Instance::wake`), and every readiness event called `notify_all`. In a cold Mac `go build`, 1.38 M of 1.45 M parks were futile wake-ups (98% of futex wakes); in the `bc` pipeline, 601 k of 811 k were futile (two shells parked in `wait4` waking on every pipe byte).

### Design and lost-wakeup invariant

The single kernel lock, run-lease protocol, and syscall-retry model are unchanged; only who is woken changes:

- Tasks blocked in `futex`, `wait4`, `nanosleep`/`clock_nanosleep`, or pipe `read`/`readv`/`write`/`writev` park on a per-task condition variable and register in a narrow-waiter table under the kernel lock. All other waits (`poll`/`select`/`epoll`, sockets, eventfd, timerfd, `flock`, stops, `vfork`, leases, `Proc::wait`) remain on the shared condition variable.
- `notify_all` wakes the shared condition variable and every narrow waiter.
- Narrower notifiers skip unrelated waiters safely because parking and notifying both hold the kernel lock:
  - `notify_tids(tids)` (futex wake): wakes only the dequeued tasks (falling back to `notify_all` if any is not parked narrow).
  - `notify_pipe(id)` (pipe byte arrival or space): wakes shared waiters (`poll`/`select`/`epoll`) and narrow waiters on that pipe. EOF, peer close, resize, and `splice`/`sendfile` keep calling `notify_all`.
  - `notify_files()` (`close`, `dup3`, locks, sockets): wakes shared waiters and pipe waiters, skipping `futex`/`wait4`/`nanosleep`.
  - `notify_task(tid)` (`tgkill`/`tkill`): wakes shared waiters and that task.
  - `notify_shared()` (lease stop/resume, `epoll` readiness refresh): wakes shared waiters only.

### Measured impact

| Workload | Mac before → after | S24 before → after | Futile wake-ups |
| --- | ---: | ---: | ---: |
| `go build` cold (889 MiB) | 32.0 → 29.2 s (−9%) | 228 → 200 s (−12%; lock share 24–25% → 11–12%) | −94% (1.5–1.7 M → 98 k) |
| `go test` cold (889 MiB) | — | 267 → 232 s (−13%; lock share 29–30% → 15–17%) | −93% (2.2–2.4 M → 150 k) |
| `bc \| bc \| md5sum` full | 71.1 → 53.3 s (−25%) | 366 → 278 s (−24%; lock share 29–31% → 26–30%) | ~100% (7.4 M → 19–32) |

Remaining futile wake-ups in Go (~71 k on Mac) are in `epoll_pwait`, which stays on the shared condition variable.

---

## 2. Per-address-space lock and fast page faults (Option B, built 2026-11-27)

After narrow waiters, hold-time profiling (`7dd8e3a`) on the S24 showed what remained of the kernel-lock wait:
- In cold `go build` / `go test`, **64% of sampled lock wait** came from 1.7–2.5 M translated-code page faults (2–4 µs each) queueing behind other processes' holds (`execve` 13.3 ms mean, task exit 2.7 ms, `read` 126 µs, 1 s store sync). Step 1 counters (`kernel/src/profile/steps.rs`) confirmed **84–87%** of contended Go fault waits sat behind a holder in a *different* address space.
- In `bc`, the lock was busy with real work (28 futile wake-ups total): three processes handing bytes across two pipes (`writev` 100 s, `read` 40 s held on S24).

### Design (`kernel/src/task/mmlock.rs`, `fastfault.rs`, `a5147c4`/`d6433e6`)

Inspired by Linux `lock_vma_under_rcu()` and gVisor `MemoryManager` ([references.md](references.md#per-address-space-lock)):

1. **Per-space lock and enforced order:** Each `Space` guards its `Mm` behind its own mutex. Lock order is strictly **kernel lock → space lock → frame pool / file backing**. Taking the kernel lock or a second space lock while holding a space lock panics rather than deadlocking; kernel-path guards borrow the kernel guard so Rust rejects holding one across a condition-variable wait.
2. **Fast-path page faults (`Mm::fault_alone`):** On `XL_FAULT` from translated code, a task first acquires only its own space lock and resolves the fault if: no kick is pending, `fault_needs_stop` is false (fresh anonymous page or read/exec PTE upgrade; file faults and COW keep their stop), `Mm::fault` succeeds with no code invalidation, and no memory/translation trace is recording. Otherwise it drops the space lock and retries on the normal kernel-locked path.
3. **Run-lease soundness:** The task **keeps its run lease** across the fast fault, so to the lease protocol a fast fault is part of running translated code. A stopper that kicks it waits for its lease as usual; `xl_run` checks the kick flag immediately on re-entry and exits to the locked path. No new wake-up is needed because the fast path never parks or wakes.
4. **CPU timers:** Elapsed thread CPU time of a fast-path round trip accumulates on the thread and is charged at the next locked exit.

### Unlocked exit teardown (A1 and A2, built 2026-11-27)

- **A1 (`2687790`):** When the last task of an address space exits, it removes the `Space` under the kernel lock, drops it (returning frames to the pool, which has its own lock) **after unlocking**, and publishes the exit in a second brief hold so `wait4` and `close` never see unreleased memory. (`execve` still drops its old space under the lock: < 1 ms total in Go because Go spawns via `vfork`-style clones.)
- **A2 (`1fe86a5`):** In the same unlocked window, the exiting task counts and snapshots its exclusive code arena for the idle image cache before inserting it on the second hold.

### Measured impact

| Measurement | Before | After B | After A1 + A2 |
| --- | ---: | ---: | ---: |
| Mac `go build` / `go test` quiet medians | 29.15 / 33.83 s | 28.12 (−3.5%) / 32.17 s (−4.9%) | 28.2 / 32.6 s (Mac lock wait < 1 s) |
| Mac sampled lock wait, `go build` / `go test` | 2.2 / 3.5 s | 0.8 (−64%) / 1.3 s (−63%) | 0.7–0.9 s (`go build` exit hold 0.44 → 0.08 s, −82%) |
| S24 `go build` sampled lock wait (medians, alternating) | 20.9 s (13.0%) | **10.2 s (6.7%, −51%)** | Not measured on S24 |
| S24 `go test` sampled lock wait (medians, alternating) | 32.9 s (17.0%) | **17.6 s (9.2%, −47%)** | Not measured on S24 |
| Go faults handled without kernel lock | 0% | **92%** (1.56 M / 2.33 M) | 92% |

On the S24, thermal variation moved translated-code time by 94–150 s across runs (masking wall medians: 157.4 → 150.5 s `go build`, 192.9 → 191.9 s `go test`), while non-translated-code time dropped cleanly (−12 s / −10 s) and lock-wait share halved. Regression gates passed on Mac (`make check`, `fault-race` 300 s + 60 s with 0.5 ms artificial fault hold, 10-min 8-thread stress with `PL_CHECK_POOL=1`, BusyBox, libc-test, Step 7 Python, 100 install/uninstall cycles flat).

---

## 3. Rejected and deferred alternatives

- **Rejected — Option C (lock per pipe):** Moving pipe I/O off the kernel lock only helps `bc`-like pipe workloads (≤ 2.5–3.8 s in Go) while introducing per-pipe condition variables, two-pipe lock ordering (`splice`), and lost-wakeup hazards with `poll`/`epoll`/`close`/`dup3` (decision D17).
- **Rejected — Lockless syscalls under the run lease:** Every syscall touching descriptors, processes, futexes, or the store would need its own lock anyway (C + B without clean boundaries).
- **A4 (bulk pipe copy & narrow `Proc::wait`):** The bulk pipe copy (`VecDeque` slices instead of byte-by-byte, `kernel/src/syscall/pipe.rs`) was done on 2026-11-29: pipe throughput 0.9 → 3.4 GiB/s on the Mac, `bc` wall −3% ([results.md](results.md#pipe-copy-cpu-time-and-pidfd_open-2026-11-29)). Parking `Proc::wait` on its own `Completion` instead of `Instance::wake` (`kernel/src/task/instance.rs:254-267`) remains a small deferred cleanup.
- **Deferred — Named wake-ups for `epoll_pwait`/`poll`/`select`:** Would eliminate most of the ~71 k remaining futile wake-ups in Go, but the time at stake is small after B.
