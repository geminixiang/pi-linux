# Step 4 results

**Open decision: visibility of writes to existing `MAP_PRIVATE` mappings.** §2 calls for updating resident cache frames on `write()`. The implementation instead keys clean frames by file revision and never patches a frame already mapped in another address space. New mappings see new bytes. Existing private mappings may keep old bytes; a nonresident page fault can see current object bytes. Linux does not specify this visibility for `MAP_PRIVATE`, but this is stricter isolation than the project design promised. Keep versioned frames, or require coherent updates (which need coordination across all mms sharing the frame, including code-cache invalidation)? The code does not silently write into a frame another host task may be executing from.

The **store recovery** decision is resolved: replay metadata strictly and keep contents in place. See [design §4](design.md#4-the-file-system) and [T3](design.md#t3-the-kernel-alone). An ordering probe reproduced why this matters on both macOS and Alpine: SIGKILL after an in-place truncate but before a journal append leaves the old record and an empty object. That probe is not counted in the 1,000-kill result.

## Exit tests and budgets

| Gate | Measured result |
| --- | --- |
| Bootstrap via `pl_file_write` + guest BusyBox tar; compare with VM | **Pass.** 515 manifest entries match, including modes, numeric ids, link targets, and file contents. Both SHA-256: `d423d2b25a0ccdf847da27121fc954caab4edfc6733d0b062256e284fc5217ef`. |
| `apk --version` and `apk info` | **Pass.** Both exit 0 with matching stdout against native in the pinned root. `apk info` prints 16 package names. |
| §6 kill workload | **Pass for offline `apk add`.** 1,000 counted host SIGKILLs after apk began mutating the store; each reopen through `pilinux fsck` exited 0. Sampled journal lengths 250–90,808 bytes; 271 trials removed one unreferenced object, no missing or torn objects were reported. |
| BusyBox upstream suite failure parity | **Not met.** The final run had 16 distinct guest failures vs 14 native; it reproduced all 14 native failures and added `du-h-works` and `pidof (exit with success)`. Both runners finished and exited 1. |
| Mac BusyBox suite ≤5× native VM | **Not met.** Final run: 304.98 s guest vs 32.89 s native, **9.27×** (limit 164.45 s). |
| S24 1,000 × `busybox true` ≤5× native | Deferred, no measurements. |

`make check` passed on the Mac, including the Mac and Android builds, 21 Rust tests, native instruction comparisons, shared-cache fork and process-group fixtures, and read-only and writable C ABI cases. Cut tests cover each byte of an atomic replacement record, an independent randomized name/link/size/attribute model, size repair, and snapshot replay when the old journal prefix survives. The shared-cache fixture changes a child W+X mapping and checks that the parent still executes the original code. The memfd fixture reopens and reads through `/proc/self/fd/N`, then executes it with a shebang.

## Workloads and evidence

- Alpine archive: `alpine-minirootfs-3.24.4-aarch64.tar.gz`, SHA-256 `4b14c18f7e90a063b61462ea1462a5732c154bf6adad594974fe6487cd98a8de`. The clean-install manifest uses the StoreFs tree without runtime mounts. The native arm used the same archive and `alpine:3.24` in Colima profile `pi-sandbox`, not the container image's own installed package set.
- BusyBox source tests: upstream 1.37.0, SHA-256 `3311dff32e746499f4df0d5df04d7eb396382d7e108bb9250e7b519b837043a4`. The same Alpine applet binary, tests and options configuration run in both arms, with `SKIP_INTERNET_TESTS=1`. The native command is timed inside the VM after staging files; the Mac timing includes `pl_open` and `pl_close` but excludes staging. The first full run (diagnostic and not isolated from local build/test activity) had 56 distinct guest failures vs 14 native and took 485.45 s vs 32.93 s (14.74×). The final run reduced this to two guest-only failures. A focused guest run confirmed that `dd` gets a 65,536-byte short read from `/dev/zero` for `bs=1M count=1`, leaving a 64 KiB file for `du`; it also confirmed that `/proc` does not enumerate numeric process directories, which `pidof` needs.
- Kill control: VM `apk mkpkg -c none` generates a local package with 192 small files, no install scripts, and no external repository. The un-killed guest install and `apk info -e pi-step4-fixture` both returned 0. The driver chooses a reproducible random journal-length threshold on an independent store clone, checks actual SIGKILL status, then runs `fsck`. This tests interrupted package mutations without pulling forward networked installs or claiming a power-loss test.
- Local evidence: `build/step4/install-check/run.WHzoG9/`, `build/step4/apk-vm/`, `build/step4/kill-check/run.w4eoiv/`, `build/step4/busybox-check/run.xb0jdy/` (first full run), `build/step4/busybox-check/run.km57zo/` (final), `build/step4-final-check.log`.

## Reproduce

```sh
make check
scripts/check-step4-install.sh "$ALPINE_ARCHIVE"
scripts/check-step4-kill.sh "$ALPINE_ARCHIVE"
scripts/check-step4-busybox.sh "$ALPINE_ARCHIVE" "$BUSYBOX_SOURCE" "$BUSYBOX_CONFIG"
build/pilinux-mac run --store "$INSTALLED_STORE" /sbin/apk --version
build/pilinux-mac run --store "$INSTALLED_STORE" /sbin/apk info
```

## S24 cases left

- Time 1,000 × `busybox true` in one guest shell against the same native loop with the pinned binary; report both times and the ratio.
- Smoke-test first install through the C ABI and guest tar in `:linux`, then reopen and run `apk --version` and `apk info`. Check that the existing step-3 C ABI remains compatible in the chosen hosting.
- Keep the separate 60-minute screen-off service check from [the hosting decision](decisions.md) deferred until the phone is on Wi-Fi.
