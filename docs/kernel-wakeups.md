# Wake-ups under the kernel lock

**Built on 2026-11-23; measured on the Mac, then on the S24 on 2026-11-25 and 27 ([On the S24](#on-the-s24): −12% `go build`, −13% `go test`, −24% `bc`).** Waking only the tasks an event is for removes almost all futile wake-ups and takes the `bc` pipeline from 4.32 to 3.01 s (reduced bound) and from 71 to 53 s (full), and a cold `go build` from 32.0 to 29.2 s. The BusyBox suite ran in 100 s at the gates (139 s at the previous gates, not a controlled pair). The kernel lock is not split. Every regression gate passes. See [Built](#built).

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
3. **Events that can name their targets get a narrower call**, and only these skip anybody (the last three were added while building, when the Go build showed where its wake-ups came from):
   - `notify_tids(tids)`: a futex wake names the tasks it took off the queue. Only those are woken. If one of them is not a narrow waiter at that moment (it is waiting for something else, for example a lease), the call falls back to `notify_all`.
   - `notify_pipe(id)`: a pipe that got its first byte, or room after being tight, wakes the shared condition variable (tasks in `poll`, `select` and `epoll` wait there) and the narrow waiters of that pipe.
   - `notify_files()`: a descriptor event that is not one pipe's (`close`, `dup3`, a released lock, a socket, `splice`) wakes the shared waiters and every waiter on a pipe, not the futex, child and sleep waits, which no descriptor can end.
   - `notify_task(tid)`: a thread-directed signal (`tgkill`, `tkill`) wakes the shared waiters and that task.
   - `notify_shared()`: lease stop and resume, and the descriptor-readiness refresh for `epoll`, wake only the shared waiters. That refresh ran `notify_all` after every successful read, write, close and `fcntl` of an instance that has any epoll, timer or event descriptor open, which is every Go program.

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
- Signals to a process, exits, exec, timers and instance shutdown call `notify_all`, unchanged. `close`, `dup3`, `flock` and record locks call `notify_files`; of `fcntl` only the record-lock commands wake anybody now (a resized pipe still does, through the pipe path), since the other commands cannot let another task continue.
  - A lease event concerns tasks waiting in `await_resume` or draining a stop; both wait on the shared condition variable, and a narrow waiter asks for its lease again only after its own wait has ended.
  - A reaped child and an auto-reap now call `notify_all`, so that a sibling thread parked in `wait4` sees that its child is gone; before, it relied on the next unrelated wake-up.
- Any wake-up may still be spurious: a woken task runs its syscall again, as today.

### What it costs

One condition variable per worker thread, a table entry per narrow waiter (a few words, under the kernel lock), and a walk over that table on `notify_all`. The table holds parked tasks only; the largest count seen in the Go build is the number of threads of the largest process.

## Built

Two commits: the counters (`afc7955`) and the waker with its calls (`6994695`). The lock, the leases and the syscall retry model are unchanged. The waker is `kernel/src/task/waker.rs`; the task loop decides how a blocked attempt parks, `Files` remembers which pipe an attempt blocked on and which pipe changed.

Mac, Apple M4, same stores and binaries as [perf-results.md](perf-results.md); "before" is the commit with the counters only. Quiet runs: no profiler, no emulator, nothing else of mine running; ordinary background work was not stopped.

| Quiet, whole run | Before | After | Change | Native VM |
| --- | ---: | ---: | ---: | ---: |
| `bc` pipeline, reduced bound, median of five | 4.32 s [4.28–4.73] | 3.01 s [2.98–3.49] | −30% | 0.51 s |
| `bc` pipeline, full bound, two runs | 71.65, 70.51 s | 53.14, 53.38 s | −25% | 10.13 s (7.0× → 5.3×) |
| Cold `go build` and run, 889 MiB, three runs | 32.03, 31.55, 32.25 s | 29.51, 29.17, 29.08 s | −9% | 3.8–4.5 s |

| One profiled run each | `bc` reduced, before → after | `go build`, before → after |
| --- | ---: | ---: |
| Futile wake-ups | 601,540 → 41 | 1,378,441 → 89,233 |
| Sampled wall | 4.20 → 3.12 s | 33.84 → 29.35 s |
| Translated code | 1.71 → 1.65 s | 19.69 → 18.79 s |
| Waiting for the kernel lock | 1.31 → 0.63 s | 4.78 → 2.01 s |
| Other kernel work | 0.93 → 0.67 s | 0.66 → 0.32 s |
| Contended lock wait, summed over tasks | 2.60 → 1.21 s | 33.9 → 13.9 s |

- What is left in the Go build is `epoll_pwait` (70,796 futile wake-ups: it waits on the shared condition variable and every lease and readiness event reaches it), then `futex` (11,952), `wait4` (4,387) and `nanosleep` (2,096), which `notify_all` still wakes.
- The full `bc` run still spends 9.0 s of 53.6 s waiting for the lock and 10.1 s in other kernel work, with 18 futile wake-ups in all: that remainder is real hand-over between a writer and a reader that exchange a few bytes at a time, not wake-ups.

Regression gates on the final build (`build/kernel-lock/gates.log`), each as its own results page describes it:

| Gate | Result |
| --- | --- |
| `make check` | pass, 70 Rust tests (four new ones for the waker) |
| `cargo build`, `go build`, `go test` at 889 MiB against the VM | exit 0 on both sides, same output |
| BusyBox test suite against the VM | the same 13 unique failures; guest 100.46 s, native 32.71 s, **3.07×** (4.25× at the previous gates; one run each) |
| Scoped libc-test | 266 cases, 12 failures natively and 12 on pi-linux |
| Step 7 with the seven-module Python suite | same tree hash; 1,183 tests, 117 skips, `SUCCESS` on both sides; offline `apk add` 1.11 s against 0.35 s natively (3.17×; 1.69 s and 4.45× at the Step 7 closeout) |
| Ten-minute eight-thread stress with the pool audit | exit 0: 4,757,485,568 checked increments, 18,583,928 map/unmap rounds, 580,752 fork/wait pairs (4,379,019,008 at the previous gates); pool references consistent |

**The phone:** see [On the S24](#on-the-s24). The Python test that fails one run in ten on the phone ([s24-results.md](s24-results.md#the-one-python-difference)) is about cold call latency and is not addressed by this.

## On the S24

**Measured on 2026-11-25 and 2026-11-27: narrow waiters take a cold `go build` from 228 to 200 s (−12%), a cold `go test` from 267 to 232 s (−13%) and the `bc` pipeline at the full bound from about 366 to 278 s (−24%), and remove 93–94% of the futile wake-ups in Go and all of them in `bc`.** What is left of the lock wait on the phone is the subject of [kernel-lock.md](kernel-lock.md).

`:linux` as a foreground service, nothing shown and no input sent, the hosting of the earlier S24 numbers ([s24-results.md](s24-results.md)). The two builds alternated:

- before: `build/s24/before.apk`, `afc7955` (the counters only)
- after: `build/s24/after.apk`, `33bbb3c` (narrow waiters)

Every run was profiled. Medians, range in brackets; times are the profile's sampled wall.

| S24, 2026-11-25 | Before | After | Change |
| --- | ---: | ---: | ---: |
| `go build` cold | 228.0 s [227.5–305.5] | 200.2 s [194.2–209.5] | −12% |
| share waiting for the kernel lock | 24–25% | 11–12% | |
| translated code / lock wait / other kernel / translation, median run | 126.8 / 53.6 / 5.4 / 15.6 s | 130.3 / 24.4 / 4.1 / 15.4 s | |
| futile wake-ups | 1.50–1.71 M | 98 k | −94% |
| `go test` cold | 267.0 s [258.5–290.5] | 232.0 s [192.5–247.7] | −13% |
| share waiting for the kernel lock | 29–30% | 15–17% | |
| translated code / lock wait / other kernel / translation, median run | 130.3 / 78.0 / 7.7 / 18.9 s | 142.0 / 35.4 / 5.8 / 18.3 s | |
| futile wake-ups | 2.21–2.39 M | 150–156 k | −93% |
| `bc` pipeline, full bound | 353.3 s [212.2–378.8] | 267.6 s, one clean run | see the reruns |
| share waiting for the kernel lock | 29–30% | 26% | |
| futile wake-ups | 3.3–7.9 M | 26 | |

- The order was before-after, after-before, before-after. Two `bc` "after" runs overlapped a test the user ran in pi (17:32–17:37, 277.4 and 244.7 s) and are left out. Android killed the test processes for low memory once (18:33); that run was repeated.
- Conditions (`build/s24/lock.log`, `lock2.log`): battery 32.4–41.8 °C; on the charger until about 18:21, then not; the user was on other apps during most Go runs. The native `bc` took 24.5 s at 17:29 and 57–65 s afterwards: the phone's own speed changed more than twofold during the session.
- An earlier A/B of the same two builds on the night of 23 November (`build/s24/session3b.log`) agrees: the `go build` lock wait went from 47.6–49.6 s to 22.7–25.0 s.

### `bc` reruns, 2026-11-27

After, before, after (`build/s24/rerun.sh`), plus the hold-time run of the same day (the after build with `7dd8e3a`'s hold timers). Nobody used the phone during any of them (sampled every 20 s, `build/s24/rerun.watch`). The charger was out and the screen off, and **the phone slept during every run**: the test app holds no wake lock. The table gives the awake time (the guest's own wait, equal to the sampled wall within 3 s) and the elapsed time with sleep.

| 2026-11-27 | Awake | Elapsed with sleep | Lock wait (share) | Other kernel | Futile wake-ups | Native `bc` | Battery |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| after + hold timers | 337.8 s | 450.1 s | 101.0 s (30%) | 74.4 s | 28 | 60.8 s | 38.1 °C, 92%, no charger |
| after, rerun 1 | 313.8 s | 467.3 s | 92.5 s (29%) | 69.9 s | 32 | 68.0 s | 35.7 °C, 91%, no charger |
| before, rerun 2 | 425.7 s | 661.2 s | 133.8 s (31%) | 101.2 s | 7,438,685 | 47.6 s | 30.2 °C, 84%, no charger |
| after, rerun 3 | 278.2 s | 345.3 s | 82.6 s (29%) | 65.3 s | 19 | 23.7 s | 32.3 °C, 82%, no charger |

- The before run is 36% and 53% slower than the after runs on either side of it. Over both days, the three clean after runs have a median of 278.2 s [267.6–313.8]; the four before runs 366.1 s [212.2–425.7]. −24%, as on the Mac (−25%).
- **In `bc` the share of lock wait did not fall** (29–31% before, 26–30% after) though the futile wake-ups are gone: they cost lock wait and other kernel work in proportion. What is left is the hand-over between the three processes at the two pipes ([kernel-lock.md](kernel-lock.md#who-holds-and-for-how-long)).
- The native `bc` moved from 23.7 to 68.0 s in the same hour, so a guest-to-native ratio says nothing here.
- A first attempt at the before rerun (02:58) gave no result: Android killed the test app's main process for low memory at 03:20 while `:linux` ran on (`build/s24/bc.5B0NPV/exit-info.txt`). It was repeated.

### Go with the hold timers, 2026-11-27

One run each of the after build with `7dd8e3a`, screen off, no charger, nobody on the phone, the phone did not sleep: `go build` 178.9 s with 29.3 s (16%) of lock wait, `go test` 209.1 s with 34.2 s (16%). The lock-wait share is higher than in the after runs of 25 November (11–12% and 15–17%): timing every hold adds two clock reads to each of about 2 M holds. Those runs are the measurements in [kernel-lock.md](kernel-lock.md).

### Verdict

Narrow waiters did on the phone what they did on the Mac. **Go still waits for the kernel lock 11–17% of its sampled wall and `bc` 26–30%,** over the line of about 15% set for starting a design. [kernel-lock.md](kernel-lock.md) is that design: two thirds of the Go lock wait is page faults queueing behind other processes.

## Not in this design

- **Splitting the kernel lock, or running syscalls without it under the run lease.** The 2026-11-21 decision stands until the wake-ups are out of the numbers; what is left of the lock wait afterwards is the evidence for or against that work. That evidence and the design are in [kernel-lock.md](kernel-lock.md).
- **`epoll_pwait`, `poll` and `select`** stay on the shared condition variable; the 70,796 futile wake-ups left in the Go build are there. Naming their targets needs the readiness of each watched descriptor at wake time.
- **Process-directed signals, exits and timers** still wake everybody.
- The pipe copies byte by byte under the lock (`VecDeque` iteration). It is a separate, small change and is measured separately.

## Open questions

| | Question | Default taken here |
| --- | --- | --- |
| U1 | Is the phone needed before this merges? The mechanism is host-independent and the counters prove the wake-ups are gone; the gain in seconds on the S24 is unknown until it runs there. | Answered: measured on the S24 on 2026-11-25 and 27 ([On the S24](#on-the-s24)). |
| U2 | Is what remains of the lock wait worth a design for pipe I/O without the kernel lock (under the run lease)? In the full `bc` run it is 9 s of lock wait and 10 s of other kernel work of 54 s. | Not proposed: [kernel-lock.md](kernel-lock.md) §2 weighs it against narrower splits. |
| U3 | Give `epoll_pwait`, `poll` and `select` named wake-ups too? It would remove most of the 89,233 futile wake-ups left in the Go build; the time at stake on the Mac is under the 2.0 s of lock wait that remain. | Open. Measure on the S24 first. |
