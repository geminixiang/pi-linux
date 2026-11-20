# Step 5 results — closed on Mac; Android execution deferred

The Mac exit gates passed: `make check`, scoped libc-test parity, and the ten-minute eight-thread stress and pool audit. Full libc-test results remain visible below. The conditional entry `ISB` recovered most of the BusyBox slowdown: **5.34×** native with the sampler, versus **6.95×** with an unconditional barrier. The lock and lease protocol are unchanged; measure revocation in the actual goal programs in [Step 7](design.md#step-7-apk-add-python3-git-curl-works) before revisiting them.

**Decision already recorded: anonymous `MAP_SHARED` is supported for data and futexes, but `PROT_EXEC` is rejected at `mmap` and `mprotect`.** The shared backing survives `fork`, including when the first fault is after the fork. Executable shared aliases would need cross-mm code invalidation; the current revocation stops only the writer's mm. Shared writable *file* mappings remain deferred.

There is a separate keying requirement even if `MAP_SHARED` is deferred: omitting `FUTEX_PRIVATE_FLAG` on a private anonymous mapping does not make the current physical frame its identity. The native test queues a waiter without the flag, confirms it is queued with `CMP_REQUEUE`, forks, and forces COW before waking it. The wake still returns one. Our [fork/COW test](../kernel/src/mm/tests.rs) checks that a private write changes the frame, so looking up the wake by frame would lose it. Use `(mm, address)` for private anonymous backing even on this syscall path; use `(frame, offset)` only for genuinely shared mappings, retaining the frame while a waiter uses the key.

[Native reference fixture](../tests/step5-futex-keys.S): both modes exit 0 on the aarch64 Alpine VM. In `shared` mode the parent executes `1`, the child modifies the shared page through an RW alias, and the parent executes `2` through its RX alias. Before anonymous `MAP_SHARED` was implemented, pi-linux exited 10 at `mmap(..., 0x21, ...) = -EINVAL`. This demonstrates the Linux alias behaviour; it is not a pi-linux stale-code reproduction. Evidence: `build/step5/futex-keys.log`.

The arena decision is closed: [design §3](design.md#code-arenas-and-threads) specifies one shared arena per mm, concurrent runners, one translator mutex, and separate writable and executable views. The arena lease used in Step 4 is gone. There is no instance-wide code-memory cap yet.

## Checks and measurements

| Gate, in test order | Result |
| --- | --- |
| Mac xlat: Darwin alias, concurrent `B` patch stress and publication | **Pass.** 1,000,000 rewrites all reached one of the two targets, and both were seen. At six publication pauses the source ran, lookup missed until the slot was published, and the old stub remained valid until patched. The test also dispatches to the new block while its slot is visible but the generation is odd. Two concurrent misses still produce one target block. Log: `build/step5-close-check.log`. |
| Mac xlat under ThreadSanitizer | **Pass** for the conditional-`ISB` standalone test (`build/step5/isb-tsan.log`). The cache, emitter and decoder C and test harness were instrumented; generated code and the assembly/MMU execution helpers were not. |
| Fork siblings without the arena lease | **Pass** on the shared-cache fork fixture, Mac `make check`, and BusyBox (all 13 native failures matched). Conditional-`ISB` BusyBox: 172.74 s guest, 32.34 s native (5.34×, sampled). |
| T3 mm leases, code flush/detach, CODE vs W, threaded `vfork` | **Pass** for the scripted kernel cases (`build/step5-t3-check.log`, 26 Rust tests). The unmap test uses simulated TLB/cache contents; a separate test uses real arena bindings (without executing generated code) and leaves a fork sibling running in the lease model while the stopped mm detaches. The `vfork` case scripts shared-mm membership; it is not a threaded guest run. |
| Native futex-key and shared-alias probe | Both native controls passed. The kernel checks shared data after fork and rejects `PROT_EXEC`. Futex unit tests cover private keys across COW, shared frame lifetime, requeue and bitsets. |
| musl libc-test functional and regression parity against Alpine VM | **Pass** for the 266 in-scope executables: exactly the same 12 failures. Full 284-case run: 12 native failures, 30 pi-linux failures; the 18 guest-only failures are all explicitly deferred. |
| T2 eight-thread contention and private futex across fork/COW | **Pass** on the Mac and aarch64 Alpine VM. Eight workers start from one gate and perform 40,000 total exclusive increments. The tests also check TLS, distinct TIDs, `clear_child_tid`/futex join, requeue followed by wake across COW, targeted signal delivery and `membarrier`. |
| T2 threaded code mutation, exec, timers and notification fds | **Pass** on both hosts. A worker sees the new target after a `B` write and stays running during unmap; a nonleader `exec` replaces a spinning sibling and keeps the process ID; `eventfd` semaphore readiness, `epoll` edge rearm, `timerfd`, and a `SIGALRM` interrupting an active guest pass. The final `make check` also passes all 31 Rust tests and builds Android. |
| Mac 10-minute T2 stress: eight threads, contended atomics, `mmap`/`munmap`, `fork`, and final pool refcounts | **Pass.** 600.03 s; 4,392,536,576 checked increments, 17,158,346 map/unmap rounds and 536,202 fork/wait pairs. All pool references and free entries matched at exit; only the instance root frame remained. |

The block-table high-water mark is now 24,576 occupied slots (up from 12,288), including placeholders for outgoing branches. The link array grows in the same proportion. The per-arena 32 MiB reservation is unchanged; measure memory and table pressure again with Python in Step 7.

The [Step 4 profile](step4-results.md#mac-wall-profile) attributed 30.48 s (16.2% of sampled wall) to kernel mutex acquisition in the BusyBox suite. The new sampler distinguishes time acquiring the translator mutex from time translating.

## Mac threaded stress profile

| Metric | Measured |
| --- | ---: |
| Wall | 600.03 s |
| Kernel mutex acquisition, sampled wall attribution | 169.48 s (28.2%) |
| Other kernel work, sampled wall attribution | 283.23 s (47.2%) |
| Contended kernel-lock wait, sum over direct acquisitions | 289.63 s |
| mm stops, sum from stop request through resume | 378.60 s across 20,180,145 stops (18.76 μs/stop) |

The direct lock-wait sum excludes reacquisition inside condition-variable waits and can overlap across workers. The revocation sum includes the stopped syscall/fault and its invalidation; it is not just the time waiting for kicked tasks. It overlaps with the sampler's kernel categories, so the two should not be added. Lock acquisition did not lead the sampled categories; the kernel lock was not split. Raw evidence: `build/step5/stress-600.log` and `build/step5/stress-600.tsv`.

A 20.48 s repeat with drain timing split out spent **10.88 s requesting and draining stops** (53.1% of wall), of **12.52 s stop-to-resume**. Its sampled kernel-lock category was 5.63 s; contended acquisition summed 9.57 s. This repeat used `9d325d3`; the ten-minute run used `a46c579`, before drain timing was split out. Raw repeat: `build/step5/stress-20.tsv`. The closeout binary also passed a five-second smoke run with 38,078,976 checked increments, 148,746 map/unmap rounds and 4,652 forks, with the same pool audit (`build/step5/stress-closeout-5.log`).

```sh
make build/step5-stress build/pilinux-mac
PL_CHECK_POOL=1 PL_WALL_PROFILE=build/stress-600.tsv \
  build/pilinux-mac run --root . /build/step5-stress 600
```

## libc-test comparison

Upstream `63e36e934e8f2bedf645303a90b64098e2af6c8f`, built inside aarch64 Alpine. The final comparison ran the same static and dynamic binaries in the pinned Alpine 3.24.4 root, deliberately gave each case its own stdin and timeout, and included `/dev/shm` and the VM's matching procfs in the native root. No functional or regression executable was omitted from either run; only the gate comparison excludes the documented cases. Earlier runs exposed harness issues (native tests changed the shared stdin offset; a later run lacked `/dev/shm` and procfs) and are not used below.

| Set | Executables | Native failures | pi-linux failures |
| --- | ---: | ---: | ---: |
| Functional | 145 | 6 | 20 |
| Regression | 139 | 6 | 10 |
| **Full suite** | **284** | **12** | **30** |
| **Scoped gate** | **266** | **12** | **12** |

The only exclusions are the following guest-only failures (both static and dynamic):

| Cases | Deferred by |
| --- | --- |
| `pthread_mutex_pi`, `pthread_robust`, `pthread-robust-detach` | [§3 Futex and time](design.md#futex-and-time): priority inheritance and robust lists return `ENOSYS`. |
| `socket` | [§8 Step 6](design.md#step-6-network-and-crypto): sockets. |
| `ipc_msg`, `ipc_sem`, `ipc_shm` | [§8 After the goal](design.md#after-the-goal-not-ordered-here): SysV IPC waits until a goal program needs it. |
| `sem_open`, `sem_close-unmap` | [§8 After the goal](design.md#after-the-goal-not-ordered-here): named semaphore mappings wait until a goal program needs them. |

Both variants of `sscanf_long`, `daemon-failure`, `malloc-oom`, `pthread_create-oom`, `rlimit-open-files` and `setenv-oom` now pass. `prlimit64`/`getrlimit`/`setrlimit` provide process limits, including `RLIMIT_NOFILE` descriptor allocation and `RLIMIT_DATA` growth checks. Reserving PID 1 for the virtual reaper fixes the live-parent check in `daemon-failure`.

The 282 cases that wrote profiles total **13.09 s** sampled wall. Kernel mutex acquisition accounted for **1.07 s (8.2%)**. The sum of direct contended acquisitions was **88.53 s** across workers, 88.41 s in the two `raise-race` cases alone. Stop-to-resume summed **0.023 s** (10,444 stops), including **0.010 s** requesting and draining leases. The profiles exclude the two `pthread_robust` cases killed at the 8 s limit. No change to the lock.

Evidence: `build/step5/libc-closeout/{native.tsv,guest.tsv,deferred.tsv,guest-profile.tsv}`, `build/step5/libc-closeout.log`, `build/step5/libc-native-build.log`. Rerun with `python3 scripts/check-step5-libc.py "$ALPINE_ARCHIVE" "$LIBC_TEST_BUILD" "$NEW_OUT"`.

## BusyBox profile: entry `ISB`

All four sampled runs matched the pinned Alpine VM's 13 distinct failures. The sampler attributes wall time over active workers; these are not sums of CPU time. The Step 5 comparison used commit `17b8ffd`. The diagnostic differed from it only by removing the `ISB` in `xl_enter`; it was built from an archive outside the tracked tree and is not a valid production configuration.

| Run | Guest / native wall (s) | Ratio | In `xl_enter` (s) | Translation (s) | Translator mutex (s) | Kernel lock (s) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Step 4 baseline (`6447bb9`) | 191.88 / 32.78 | 5.85× | 92.66 | 9.87 | — | 31.60 |
| Step 5 shared arenas | 231.96 / 33.36 | 6.95× | 154.47 | 5.34 | 0.033 | 28.83 |
| Step 5 diagnostic, entry `ISB` omitted | 164.55 / 32.75 | 5.02× | 88.92 | 5.55 | 0.027 | 30.37 |
| Step 5 closeout, conditional entry `ISB` (`90f743e`) | 172.74 / 32.34 | **5.34×** | 89.93 | 5.69 | 0.025 | 34.46 |

Omitting `ISB` in the diagnostic reduced sampled time in `xl_enter` by 65.55 s, isolating the entry barrier as the main regression. The production generation check restores `xl_enter` to within 1.01 s of that diagnostic. Total guest wall dropped 59.22 s versus the unconditional run; it is still 8.19 s above the diagnostic and does not meet the old 5× Step 4 budget. The closeout has other kernel changes and these are single runs, not a variance estimate. Closeout revocation totaled 0.026 s across 66 stops, of which 0.000009 s was drain. Translator-mutex acquisition stayed below 0.04 s throughout.

Raw TSVs: `build/step5/profile-step4/build/runs/run.7zCE6H`, `build/step5/profile-shared/build/runs/run.q9ohlG`, `build/step5/profile-no-isb/build/runs/run.dWuGEO`, and `build/step5/busybox-conditional-isb/run.I3mzP1`.

## Deferred Android cases

- Run the dual-view, `B` patch stress and publication tests on the S24 and 16 KiB Android emulator, in-app and in `:linux`. An Android cross-build is not an execution test.
- On the S24, repeat the 10-minute eight-thread T2 stress and final pool refcount check. Compare the contention fixture's output to native and report revocation and kernel-lock wait.
- Carry forward the [Step 4 S24 cases](step4-results.md#s24-cases-left): 1,000 × `busybox true` vs native, C ABI bootstrap and APK smoke check in `:linux`, and the 60-minute screen-off service check.
