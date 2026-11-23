# Wake-ups under the kernel lock

RESULT-PLACEHOLDER

## What the phone showed

On the S24 ([s24-results.md](s24-results.md)) waiting for the kernel lock is the largest cost after translated code itself:

| Workload on the S24 | Sampled wall | Translated code | Waiting for the kernel lock | Other kernel work |
| --- | ---: | ---: | ---: | ---: |
| `bc \| bc \| md5sum`, full bound | 305.1 s | 127.3 s | 90.2 s | 69.0 s |
| `go build`, cold | 200.6 s | 108.0 s | 46.6 s | not split out |
| `go test`, cold | 211.2 s | 101.1 s | 63.9 s | not split out |

The decision of 2026-11-21 was not to split the lock on the evidence of the time: the profile named who waits, not why the lock is busy. This page is about why.

## Why the lock is busy: every wake-up wakes everybody

A task that cannot finish a syscall parks on one condition variable, `Instance::wake`. Every event that could let somebody continue (a pipe gets its first byte, a futex is woken, a child exits, a signal is posted, a lease is resumed) calls `notify_all` on it. Every parked task then wakes, takes the kernel lock in turn, runs its syscall again, finds nothing, and parks again. It is correct by construction and it cannot lose a wake-up, which is why it was built that way.

The wall profile now counts, per syscall, the attempts that complete, the attempts that park, and the parks that follow a wake-up directly (`syscall_done`, `syscall_parked`, `syscall_futile_wake`): a futile wake-up is one that was for somebody else. On the Mac, same binaries and stores as [perf-results.md](perf-results.md):

| Mac, one profiled run | Syscalls completed | Parks | Futile wake-ups |
| --- | ---: | ---: | ---: |
| `bc` pipeline, reduced bound (4.3 s) | 1,262,000 (860,413 `writev`, 401,608 `read`) | 810,688 | **601,540**: 537,724 in `wait4`, 63,816 in `read` |
| `go build`, cold, 889 MiB (33.8 s) | about 400,000 | 1,445,800 | **1,378,441**: 857,638 in `futex`, 269,462 in `wait4`, 183,185 in `nanosleep`, 68,156 in `epoll_pwait` |

- In the `bc` pipeline two shells sit in `wait4` for the whole run. Each first byte into an empty pipe wakes the reader it is for and both shells: two of three wake-ups are futile.
- In the Go build 98% of the wake-ups of a futex waiter are futile (857,638 of 874,289 parks), and a thread in `nanosleep` is woken 183,185 times by events that cannot concern it. The build completes about 400,000 syscalls and performs 1.4 million futile wake-ups around them, each one a thread switch, a turn on the kernel lock and a repeated syscall.

So the lock is not busy with work that needs it. Splitting it would make the futile turns cheaper; not waking the tasks removes them.

## Design: narrow waiters

The single kernel lock, the lease protocol and the retry-the-syscall model stay as they are. What changes is who is woken.

1. **A task whose wait can only end in a few known ways parks on its own condition variable** and is listed, under the kernel lock, in a small table of narrow waiters with what it waits for. All other waits stay on `Instance::wake` exactly as today.
2. **`notify_all` keeps its meaning: it wakes the shared condition variable and every narrow waiter.** No existing call site changes, so every event that wakes everybody today still does.
3. **Two events get a narrower call**, and only these skip anybody:
   - `notify_tids(tids)`: a futex wake names the tasks it took off the queue. Only those are woken. If one of them is not a narrow waiter at that moment (it is waiting for something else, for example a lease), the call falls back to `notify_all`.
   - `notify_pipe(id)`: a pipe that got its first byte, or room after being tight, wakes the shared condition variable (tasks in `poll`, `select` and `epoll` wait there) and the narrow waiters of that pipe.

Which waits are narrow:

| Blocked in | Parks as | Woken by |
| --- | --- | --- |
| `futex` wait, with or without timeout | narrow, no pipe | `notify_tids` naming it, `notify_all`, its deadline |
| `wait4` | narrow, no pipe | `notify_all` (child state changes and signals already use it) |
| `nanosleep`, `clock_nanosleep` | narrow, no pipe | `notify_all`, its deadline |
| blocking `read`/`readv`/`write`/`writev` on a pipe | narrow, that pipe | `notify_pipe` for that pipe, `notify_all` |
| everything else (`poll`, `select`, `epoll`, sockets, event and timer descriptors, `flock`, stopped tasks, vfork parents, lease waits, the embedding API) | shared, as today | every call |

### Why no wake-up is lost

- Parking and listing happen with the kernel lock held, from the syscall attempt that decided to block to the `wait` that releases the lock. Every notifier holds the same lock. A wake-up therefore finds the waiter listed or finds the state already changed before the attempt.
- A narrow waiter is skipped only by `notify_tids` and `notify_pipe`. The argument is then per event:
  - A futex wake changes nothing but the woken set of the queue; only the tasks it names can make progress because of it. A requeue wakes nobody, as on Linux.
  - A pipe event concerns tasks blocked on that pipe and tasks polling. The first are that pipe's narrow waiters, the second wait on the shared condition variable, which `notify_pipe` also wakes. End of file, a closed peer, a resized pipe and a `splice` or `sendfile` through a pipe keep calling `notify_all`.
- Signals, exits, exec, `close`/`dup3`/`fcntl`, `flock`, timers, lease stop and resume, and instance shutdown call `notify_all`, unchanged.
- Any wake-up may still be spurious: a woken task runs its syscall again, as today.

### What it costs

One condition variable per worker thread, a table entry per narrow waiter (a few words, under the kernel lock), and a walk over that table on `notify_all`. The table holds parked tasks only; the largest count seen in the Go build is the number of threads of the largest process.

## Plan

Each commit passes `make check` and is measured on the two Mac workloads above, with the futile counters as the gate.

1. Count attempts, parks and futile wake-ups in the wall profile (measurement only).
2. The waker type with the narrow table; `wait4` and the two sleeps park narrow. Unit tests: a narrow waiter is woken by `notify_all`, not by `notify_pipe` of another pipe, and by its deadline.
3. Futex waits park narrow; futex wake and the `clear_child_tid` wake call `notify_tids`. Tests: the woken task runs, a second waiter on the same key stays parked, a waiter that is not narrow falls back.
4. Blocking pipe reads and writes park narrow on their pipe; the pipe peer wake calls `notify_pipe`. Tests: two pipes, a write to one wakes only its reader; `poll` on a pipe is still woken; close of the last writer still wakes the reader.
5. Regression gates after the last commit: BusyBox suite and libc-test parity, the Step 5 thread fixtures, the ten-minute stress with the pool audit, the Python seven-module suite, `go test`.

## Not in this design

- **Splitting the kernel lock, or running syscalls without it under the run lease.** The 2026-11-21 decision stands until the wake-ups are out of the numbers; what is left of the lock wait afterwards is the evidence for or against that work.
- **Thread-directed signals** (`tgkill`, 8,696 in the Go build) and **lease resume** (one `notify_all` per stop) still wake everybody. Both could name their targets; neither is among the large counts above.
- **`epoll_pwait`** stays on the shared condition variable. Its 68,156 futile wake-ups in the Go build should fall on their own once futex wakes stop reaching it.
- The pipe copies byte by byte under the lock (`VecDeque` iteration). It is a separate, small change and is measured separately.

## Open questions

| | Question | Default taken here |
| --- | --- | --- |
| U1 | Is the phone needed before this merges? The mechanism is host-independent and the counters prove the wake-ups are gone; the gain in seconds on the S24 is unknown until it runs there. | Build and gate it on the Mac; measure `go build` and the `bc` pipeline on the S24 at the next session. |
| U2 | After this, is what remains of the lock wait worth a design for lock-free pipe I/O under the run lease? | Decide from the profile after commit 4. |
