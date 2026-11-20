# Step 5 results — paused on lease design

**Decision needed: should sibling tasks get separate code arenas, or should one shared arena support concurrent readers with a separate lease for code mutation?** Step 5 needs simultaneous run leases in one mm. Keeping Step 4's arena lease unchanged serializes those tasks; removing it without replacing its protection is unsafe.

[Design §3](design.md#run-leases) uses a run lease to protect the mm and its TLBs. The [Step 4 implementation](../kernel/src/task/cache.rs#L69) uses a different resource: one runner per code arena, even across forked processes with different mms. [`xl_run_profile`](../xlat/cache.c#L302) both executes generated code and translates on a cache miss. [Translation](../xlat/cache.c#L218) can make an older host code page RW (not executable), patch an incoming edge on it, then restore RX. A sibling already executing on that page is not protected by the mm lease: both tasks would legitimately hold one. Android's dual mapping avoids the protection flip, but does not serialize the non-atomic cache metadata updates or make live patching safe.

Two paths:

- **Separate arenas for sibling tasks (recommended for Step 5):** keep the current single-runner translator contract and the existing single-task fork sharing. Put the stop/drain protocol on the mm. With its leases drained, invalidate every affected CPU TLB and code arena before resuming. This trades duplicate translations and more code memory for a smaller concurrency change.
- **Keep a shared arena:** separate concurrent execution from translation, incoming-edge patching and cache flushes. A mutation must first exclude every arena runner, including a fork child with a different mm if it shares that arena. This preserves code reuse but adds an arena-wide protocol and needs a defined ordering with mm revocation.

Neither path was implemented. The first T3 script should place A in a published block and have B miss on the target of an incoming edge from A's host page. Assert either that B gets permission to mutate only its own arena, or that B is not admitted as a writer until A drops its shared arena lease. Separately, put two tasks in translated code and one in a futex wait, then request `munmap`: no new lease after stop, no frame release after only the first runner exits, no wait for the parked task, and all three TLBs invalidated before any task reenters. These are proposed interleavings, not test results.

## Checks and measurements

| Gate | Result |
| --- | --- |
| Existing Mac `make check` | **Pass.** 22 Rust tests, T1, process and shared-cache fork fixtures, and C ABI checks. `build/step5-baseline-check.log`. This is the Step 4 baseline, not validation of Step 5. |
| Step 5 implementation and T3 lease interleavings | Not started; pending the arena decision. |
| musl libc-test functional and regression parity against Alpine VM | Not run. No kernel lock wait or revocation measurement. |
| Mac 10-minute T2 stress: eight threads, contended atomics, `mmap`/`munmap`, `fork`, and final pool refcounts | Not run. No kernel lock wait or revocation measurement. |

No change to the kernel lock. The [Step 4 profile](step4-results.md#mac-wall-profile) attributed 30.48 s (16.2% of sampled wall) to kernel mutex acquisition in its BusyBox run; it does not measure contention in either Step 5 workload.

## S24 cases left

- Repeat the 10-minute eight-thread T2 stress and final pool refcount check on-device; report revocation and kernel lock wait. Compare the contention fixture's output to native as in [T2](design.md#t2-guest-programs-against-golden-output-or-a-native-run). Deferred until the phone is back on Wi-Fi and Step 5 runs on the Mac.
- Carry forward the [Step 4 S24 cases](step4-results.md#s24-cases-left): 1,000 × `busybox true` vs native, C ABI bootstrap and APK smoke check in `:linux`, and the 60-minute screen-off service check.
