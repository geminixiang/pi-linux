# Step 4 results

**Recovery decision (resolved):** keep file contents in place and replay metadata strictly. The journal determines file size, and recovery repairs and reports torn objects. See [design §4](design.md#4-the-file-system) for write and sync order, and [§6 T3](design.md#t3-the-kernel-alone) for the cut-test oracle. The clean-install hash still compares every file's bytes.

## Evidence

A scratch probe on the Mac and in the existing `alpine:3.24` container in Colima `pi-sandbox` started with a 17-byte committed object. The child truncated the object to zero, signaled readiness, and was killed with `SIGKILL` before any journal append. On both hosts the old journal entry remained and the object was empty. Replaying the old entry could restore the length, but not the lost bytes. Appending a metadata-only record *before* changing the object moves the gap to the other side of the record; it does not make the two updates atomic. This was an ordering probe, not a `StoreFs` recovery test.

Mac `make check` passed on the existing implementation (15 Rust tests, translator checks, process fixture and C ABI test). No runtime or ABI changes were made.

## Exit tests and budgets

| Requirement | Result |
| --- | --- |
| Install through `pl_file_write` + guest `busybox tar`; match native VM tree hash | Not run; store not implemented |
| BusyBox suite has the same failure set as the VM | Not run |
| 1,000 host kills during install, followed by reopen and `fsck` | Not run; the ordering probe does not count |
| `apk --version` and `apk info` | Not run |
| BusyBox suite within 5× of native Alpine on the same Mac | No timings or ratio yet |
| 1,000 × `busybox true` within 5× native on S24 | Deferred; phone unavailable |

For the kill workload, §6 names `apk add`, but the networked install is scheduled later in §8. Try a pinned offline package fixture for step 4 once the store is ready; record the exact command and what it exercises. Do not count a bootstrap tar workload as the planned `apk add` test.

## S24 cases left

- Time 1,000 × `busybox true` in one guest shell against the same native loop with the pinned binary; report both times and the ratio.
- Smoke-test first install through the C ABI and guest tar in the `:linux` service, then reopen and run `apk --version` and `apk info`. Confirm writes persist and the C ABI still works in the chosen hosting.
- Keep the separate 60-minute screen-off service check from [the hosting decision](decisions.md) deferred until the phone is on Wi-Fi.
