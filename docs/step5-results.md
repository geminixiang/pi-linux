# Step 5 results — threads

**Decision: anonymous `MAP_SHARED` is supported for data and futexes, but `PROT_EXEC` is rejected at `mmap` and `mprotect`.** The shared backing survives `fork`, including when the first fault is after the fork. Executable shared aliases would need cross-mm code invalidation; the current revocation stops only the writer's mm. Shared writable *file* mappings remain deferred.

There is a separate keying requirement even if `MAP_SHARED` is deferred: omitting `FUTEX_PRIVATE_FLAG` on a private anonymous mapping does not make the current physical frame its identity. The native test queues a waiter without the flag, confirms it is queued with `CMP_REQUEUE`, forks, and forces COW before waking it. The wake still returns one. Our [fork/COW test](../kernel/src/mm/tests.rs) checks that a private write changes the frame, so looking up the wake by frame would lose it. Use `(mm, address)` for private anonymous backing even on this syscall path; use `(frame, offset)` only for genuinely shared mappings, retaining the frame while a waiter uses the key.

[Native reference fixture](../tests/step5-futex-keys.S): both modes exit 0 on the aarch64 Alpine VM. In `shared` mode the parent executes `1`, the child modifies the shared page through an RW alias, and the parent executes `2` through its RX alias. Before anonymous `MAP_SHARED` was implemented, pi-linux exited 10 at `mmap(..., 0x21, ...) = -EINVAL`. This demonstrates the Linux alias behaviour; it is not a pi-linux stale-code reproduction. Evidence: `build/step5/futex-keys.log`.

The arena decision is closed: [design §3](design.md#code-arenas-and-threads) specifies one shared arena per mm, concurrent runners, one translator mutex, and separate writable and executable views. The arena lease used in Step 4 is gone. There is no instance-wide code-memory cap yet.

## Checks and measurements

| Gate, in test order | Result |
| --- | --- |
| Mac xlat: Darwin alias, concurrent `B` patch stress, five-point publication test | **Pass.** `make check` ran 1,000,000 rewrites; both destinations were seen (~163 million times each in the fork-stage run), with no other result. At all five pauses a runner could enter the source; lookup missed until publication, and the old stub stayed valid until the single `B` patch. Two concurrent misses produced one target block. Logs: `build/step5-xlat-check.log`, `build/step5-fork-check.log`. |
| Mac xlat under ThreadSanitizer | **Pass** for the standalone test (`build/step5-xlat-tsan.log`). The cache, emitter and decoder C and test harness were instrumented; generated code and the assembly/MMU execution helpers were not. |
| Fork siblings without the arena lease | **Pass** on the shared-cache fork fixture and Mac `make check` (including the Android build). BusyBox matched all 13 distinct failures against the pinned Alpine VM. Guest 217.05 s, native 32.45 s (6.69×; run `build/step5/busybox/run.Q9ZHyg`). |
| T3 mm leases, code flush/detach, CODE vs W, threaded `vfork` | **Pass** for the scripted kernel cases (`build/step5-t3-check.log`, 26 Rust tests). The unmap test uses simulated TLB/cache contents; a separate test uses real arena bindings (without executing generated code) and leaves a fork sibling running in the lease model while the stopped mm detaches. The `vfork` case scripts shared-mm membership; it is not a threaded guest run. |
| Native futex-key and shared-alias probe | Both native controls passed. The kernel checks shared data after fork and rejects `PROT_EXEC`. Futex unit tests cover private keys across COW, shared frame lifetime, requeue and bitsets. |
| musl libc-test functional and regression parity against Alpine VM | Not run. No kernel-lock wait or revocation measurement yet. |
| T2 eight-thread contention and private futex across fork/COW | **Pass** on the Mac and aarch64 Alpine VM. Eight workers start from one gate and perform 40,000 total exclusive increments. The tests also check TLS, distinct TIDs, `clear_child_tid`/futex join, and requeue followed by wake across COW. |
| Mac 10-minute T2 stress: eight threads, contended atomics, `mmap`/`munmap`, `fork`, and final pool refcounts | Not run. No kernel-lock wait or revocation measurement yet. |

The block-table high-water mark is now 24,576 occupied slots (up from 12,288), including placeholders for outgoing branches. The link array grows in the same proportion. The per-arena 32 MiB reservation is unchanged; measure memory and table pressure again with Python in Step 7.

The [Step 4 profile](step4-results.md#mac-wall-profile) attributed 30.48 s (16.2% of sampled wall) to kernel mutex acquisition in the BusyBox suite. This is not a measurement of either Step 5 workload. The new sampler distinguishes time acquiring the translator mutex from time translating.

## BusyBox profile: entry `ISB`

All three sampled runs matched the pinned Alpine VM's 13 distinct failures. The sampler attributes wall time over active workers; these are not sums of CPU time. The Step 5 comparison used commit `17b8ffd`. The diagnostic differed from it only by removing the `ISB` in `xl_enter`; it was built from an archive outside the tracked tree and is not a valid production configuration.

| Run | Guest / native wall (s) | Ratio | In `xl_enter` (s) | Translation (s) | Translator mutex (s) | Kernel lock (s) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Step 4 baseline (`6447bb9`) | 191.88 / 32.78 | 5.85× | 92.66 | 9.87 | — | 31.60 |
| Step 5 shared arenas | 231.96 / 33.36 | 6.95× | 154.47 | 5.34 | 0.033 | 28.83 |
| Step 5 diagnostic, entry `ISB` omitted | 164.55 / 32.75 | 5.02× | 88.92 | 5.55 | 0.027 | 30.37 |

Omitting `ISB` reduced sampled time in `xl_enter` by 65.55 s and total guest wall by 67.41 s. This isolates the entry barrier as the main regression in this comparison; translator-lock wait is negligible, and kernel-lock time did not increase. It is one run per arm, not a variance estimate. No production fix: a branch into published code found in the table still needs the entry synchronization in §3. Raw TSVs: `build/step5/profile-step4/build/runs/run.7zCE6H`, `build/step5/profile-shared/build/runs/run.q9ohlG`, and `build/step5/profile-no-isb/build/runs/run.dWuGEO`.

## Deferred Android cases

- Run the dual-view, `B` patch stress and publication tests on the S24 and 16 KiB Android emulator, in-app and in `:linux`. An Android cross-build is not an execution test.
- On the S24, repeat the 10-minute eight-thread T2 stress and final pool refcount check. Compare the contention fixture's output to native and report revocation and kernel-lock wait.
- Carry forward the [Step 4 S24 cases](step4-results.md#s24-cases-left): 1,000 × `busybox true` vs native, C ABI bootstrap and APK smoke check in `:linux`, and the 60-minute screen-off service check.
