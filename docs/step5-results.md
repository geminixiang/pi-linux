# Step 5 results — threads

The arena decision is closed: [design §3](design.md#code-arenas-and-threads) specifies one shared arena per mm, concurrent runners, one translator mutex, and separate writable and executable views. The arena lease used in Step 4 is gone. There is no instance-wide code-memory cap yet.

## Checks and measurements

| Gate, in test order | Result |
| --- | --- |
| Mac xlat: Darwin alias, concurrent `B` patch stress, five-point publication test | **Pass.** `make check` ran 1,000,000 rewrites; both destinations were seen (~163 million times each in the fork-stage run), with no other result. At all five pauses a runner could enter the source; lookup missed until publication, and the old stub stayed valid until the single `B` patch. Two concurrent misses produced one target block. Logs: `build/step5-xlat-check.log`, `build/step5-fork-check.log`. |
| Mac xlat under ThreadSanitizer | **Pass** for the standalone test (`build/step5-xlat-tsan.log`). The cache, emitter and decoder C and test harness were instrumented; generated code and the assembly/MMU execution helpers were not. |
| Fork siblings without the arena lease | **Pass** on the shared-cache fork fixture and Mac `make check` (including the Android build). BusyBox matched all 13 distinct failures against the pinned Alpine VM. Guest 217.05 s, native 32.45 s (6.69×; run `build/step5/busybox/run.Q9ZHyg`). |
| T3 mm leases, code flush/detach, CODE vs W, threaded `vfork` | **Pass** for the scripted kernel cases (`build/step5-t3-check.log`, 26 Rust tests). The unmap test uses simulated TLB/cache contents; a separate test uses real arena bindings (without executing generated code) and leaves a fork sibling running in the lease model while the stopped mm detaches. The `vfork` case scripts shared-mm membership; it is not a threaded guest run. |
| musl libc-test functional and regression parity against Alpine VM | Not run. No kernel-lock wait or revocation measurement yet. |
| Mac 10-minute T2 stress: eight threads, contended atomics, `mmap`/`munmap`, `fork`, and final pool refcounts | Not run. No kernel-lock wait or revocation measurement yet. |

The block-table high-water mark is now 24,576 occupied slots (up from 12,288), including placeholders for outgoing branches. The link array grows in the same proportion. The per-arena 32 MiB reservation is unchanged; measure memory and table pressure again with Python in Step 7.

The [Step 4 profile](step4-results.md#mac-wall-profile) attributed 30.48 s (16.2% of sampled wall) to kernel mutex acquisition in the BusyBox suite. This is not a measurement of either Step 5 workload. The new sampler distinguishes time acquiring the translator mutex from time translating.

## Deferred Android cases

- Run the dual-view, `B` patch stress and publication tests on the S24 and 16 KiB Android emulator, in-app and in `:linux`. An Android cross-build is not an execution test.
- On the S24, repeat the 10-minute eight-thread T2 stress and final pool refcount check. Compare the contention fixture's output to native and report revocation and kernel-lock wait.
- Carry forward the [Step 4 S24 cases](step4-results.md#s24-cases-left): 1,000 × `busybox true` vs native, C ABI bootstrap and APK smoke check in `:linux`, and the 60-minute screen-off service check.
