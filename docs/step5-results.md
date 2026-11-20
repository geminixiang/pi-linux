# Step 5 results — paused on lease design

**Decided 2026-11-20: one arena per mm, shared and executed concurrently by its tasks; a mutex among translators only; no arena lease for runners.** Between flushes an arena only grows. A translator holding the arena's mutex writes a block into unused space through the writable view, synchronises it, and only then publishes it. The one published word that is ever rewritten is the `B` of an unlinked edge, replaced by another `B` in one aligned store, which the architecture permits while a sibling executes it; old and new are both correct. Flushes and detaches run under the mm stop of design §3, so there is one protocol and no second lease to order against it. Two views of the arena become the only cache mode (no protection flips), and Step 4's one-runner arena lease is deleted, for fork siblings too. This overrules the recommendation below. Separate arenas avoid only the publication rules; the mm stop, the TLB flushes and a fix to how CODE is set are needed either way, and separate arenas cost a new arena plus a full translation per thread and code memory that grows with the thread count outside the pool cap. They remain the fallback if the first test fails. Rules, numbers, the options rejected and the test order are in [design §3, "Code arenas and threads"](design.md#code-arenas-and-threads). The first T3 script below is replaced there; the second stands. Build first, in `xlat/` alone: the second view on Darwin and the cross-thread patch stress, on the Mac, the S24 and the 16 KiB emulator.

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
