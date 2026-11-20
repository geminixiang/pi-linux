# Step 4 results

**`MAP_PRIVATE` decision:** existing private mappings may keep older pages after a file write. See [accepted deviations](design.md#known-deviations-from-linux-that-the-design-accepts).

The **store recovery** decision is resolved: replay metadata strictly and keep contents in place. See [design §4](design.md#4-the-file-system) and [T3](design.md#t3-the-kernel-alone). An ordering probe reproduced why this matters on both macOS and Alpine: SIGKILL after an in-place truncate but before a journal append leaves the old record and an empty object. That probe is not counted in the 1,000-kill result.

## Exit tests and budgets

| Gate | Measured result |
| --- | --- |
| Bootstrap via `pl_file_write` + guest BusyBox tar; compare with VM | **Pass.** 515 manifest entries match, including modes, numeric ids, link targets, and file contents. Both SHA-256: `d423d2b25a0ccdf847da27121fc954caab4edfc6733d0b062256e284fc5217ef`. |
| `apk --version` and `apk info` | **Pass.** Both exit 0 with matching stdout against native in the pinned root. `apk info` prints 16 package names. |
| §6 kill workload | **Pass for offline `apk add`.** 1,000 counted host SIGKILLs after apk began mutating the store; each reopen through `pilinux fsck` exited 0. Sampled journal lengths 250–90,808 bytes; 271 trials removed one unreferenced object, no missing or torn objects were reported. |
| BusyBox upstream suite failure parity | **Pass.** Both arms have the same 13 distinct failures in the corrected reference. Both pass `du-h-works` and all `pidof` tests, including `pidof this`. |
| Mac BusyBox suite ≤5× native VM | **Not met.** Scoped-protection run without the sampler: 182.27 s guest vs 32.75 s native, **5.57×** (limit 163.75 s). |
| S24 1,000 × `busybox true` ≤5× native | Deferred, no measurements. |

`make check` passed on the Mac, including the Mac and Android builds, 22 Rust tests, native instruction comparisons, shared-cache fork and process-group fixtures, and read-only and writable C ABI cases. Cut tests cover each byte of an atomic replacement record, an independent randomized name/link/size/attribute model, size repair, and snapshot replay when the old journal prefix survives. The shared-cache fixture changes a child W+X mapping and checks that the parent still executes the original code. The memfd fixture reopens and reads through `/proc/self/fd/N`, then executes it with a shebang.

## Workloads and evidence

- Alpine archive: `alpine-minirootfs-3.24.4-aarch64.tar.gz`, SHA-256 `4b14c18f7e90a063b61462ea1462a5732c154bf6adad594974fe6487cd98a8de`. The clean-install manifest uses the StoreFs tree without runtime mounts. The native arm used the same archive and `alpine:3.24` in Colima profile `pi-sandbox`, not the container image's own installed package set.
- BusyBox source tests: upstream 1.37.0, SHA-256 `3311dff32e746499f4df0d5df04d7eb396382d7e108bb9250e7b519b837043a4`. The same Alpine applet binary, tests and options configuration run in both arms, with `SKIP_INTERNET_TESTS=1`. The native command is timed inside the VM after staging files; the Mac timing includes `pl_open` and `pl_close` but excludes staging. The first full run (diagnostic and not isolated from local build/test activity) had 56 distinct guest failures vs 14 native and took 485.45 s vs 32.93 s (14.74×). The pre-follow-up run reduced this to two guest-only failures (16 vs 14). The follow-up fixed `/dev/zero` short reads for `bs=1M count=1` and added live numeric directories and process metadata to `/proc`. A separate reference-harness fix removed one false native failure (`pidof this`).
- Kill control: VM `apk mkpkg -c none` generates a local package with 192 small files, no install scripts, and no external repository. The un-killed guest install and `apk info -e pi-step4-fixture` both returned 0. The driver chooses a reproducible random journal-length threshold on an independent store clone, checks actual SIGKILL status, then runs `fsck`. This tests interrupted package mutations without pulling forward networked installs or claiming a power-loss test.
- Local evidence: `build/step4/install-check/run.WHzoG9/`, `build/step4/apk-vm/`, `build/step4/kill-check/run.w4eoiv/`, `build/step4/busybox-check/run.xb0jdy/` (first full run), `build/step4/busybox-check/run.km57zo/` (pre-follow-up), `build/step4/followup/` (follow-up), `build/step4-final-check.log`.

## Mac wall profile

First full instrumented run (`build/step4/followup/profile/run.75kN3W/guest-profile.tsv`): 315.12 s sampled wall, 315.16 s external wall. The sampler uses ~1 ms intervals. Each interval is split equally among workers not parked on a condition variable or host fd; an interval with none is attributed to idle/wait. The table is a wall-clock attribution, not a sum of per-thread elapsed or CPU time. `execve` is the loader/rebind service, including initial spawn and excluding nested store I/O; lazy translation runs later and is reported separately. A C MMU/TLB hit or refill within `xl_run` counts as translated execution; the fault/COW row is the kernel's fault handler.

| Phase | Seconds | Share |
| --- | ---: | ---: |
| Block translation | 144.36 | 45.81% |
| Translated execution and dispatcher | 93.11 | 29.55% |
| Kernel mutex acquisition | 31.45 | 9.98% |
| Other kernel work (including task teardown) | 29.35 | 9.31% |
| Store object and journal I/O | 3.08 | 0.98% |
| No active worker | 2.97 | 0.94% |
| Cache lease bookkeeping | 2.96 | 0.94% |
| Syscall 220: fork/vfork service | 0.39 | 0.12% |
| Syscall 221: exec/spawn load and rebind | 1.24 | 0.39% |
| Syscall 66: `writev` | 3.00 | 0.95% |
| Syscall 63: `read` | 2.50 | 0.79% |
| Syscall 260: `wait4` service excluding parking | 0.31 | 0.10% |
| Other syscalls, per-number breakdown in TSV | 0.17 | 0.05% |
| Page fault/COW handler | 0.21 | 0.07% |

A second full guest run split translation into arena permission changes and the rest. Before scoping the protection range, the guest took 321.58 s (321.54 s sampled): `mprotect` accounted for 138.85 s (43.18% of sampled wall), and the rest of translation for 12.27 s (3.82%). The first optimization therefore preserves the RW→RX policy but limits `mprotect` to the emitted block and any older incoming branch sites. The T1 regression places an incoming edge on an earlier host page and checks that it still chains after the target is emitted.

| Full-suite run | Guest wall | Native wall | Permission changes | Other translation | Translated execution + dispatcher |
| --- | ---: | ---: | ---: | ---: | ---: |
| Whole-arena protection, profiled | 321.58 s | —¹ | 138.85 s | 12.27 s | 93.96 s |
| Scoped protection, profiled | 182.90 s | 32.77 s | 10.85 s | 10.16 s | 91.09 s |
| Scoped protection, no sampler | 182.27 s | 32.75 s | — | — | — |
| Scoped protection + shorter split check, with finer sampler | 188.67 s | 32.72 s | 11.10 s | 10.17 s | 94.14 s |
| Scoped protection + shorter split check, no sampler | 182.19 s | 32.73 s | — | — | — |

¹ This guest baseline used the same staged corpus and parity fixes, but a trial native harness ran directly in a Docker-imported root with Docker's injected `/etc` files. Its 17.42 s is not used for the budget. The runs used for the final ratio use the pinned chroot and the corrected PID namespace. Raw TSVs: `translation-baseline/run.C3uwbM`, `scoped/run.PXkkxI`, and `split-profile/run.QVlnos` under `build/step4/followup/`.

The finer profile measured **91.11 s (48.3%)** inside `xl_enter` (generated instructions and their runtime helpers), versus **3.03 s (1.6%)** in the C dispatcher outside it. Kernel lock acquisition was 30.48 s (16.2%). The scoped-protection run is 18.52 s over the 5× limit; even removing all of its sampled permission-change cost would not close that gap in isolation.

The second candidate shortened the generated page-crossing guard by one instruction without changing NZCV, the page table, or the slow path. It passed T1 and suite parity. Four alternating focused runs per arm gave medians of 1.807 → 1.771 s for `copy` and 0.994 → 0.976 s for `chase`, with identical checksums. The uninstrumented suite took 182.19 s versus 182.27 s without it (0.08 s, 0.04%); both rounded to 5.57× native and had exact parity. This is not a clear suite gain, so the candidate was dropped. The finer sampler is retained. Evidence: `split-ab.json` and `split-uninstrumented/run.wZbBRb` under `build/step4/followup/`.

**Open design question:** should step 4 pull forward the §8 optimization that shares a TLB check across multiple guest accesses off the same base? Generated execution is the largest remaining category, not block translation, and the one-instruction change did not move the suite. Sharing a check changes emitted-block assumptions: it would need to preserve the precise faulting PC, split-access precision, and page permissions. No such change was made. The 5× Mac budget remains open.

The follow-up native trace (`build/step4/followup/native-du-pidof.strace`) confirmed a complete 1 MiB `/dev/zero` read and `/proc` enumeration followed by `stat`, `exe` and `cmdline`. The old chroot bound the VM's procfs but kept a separate container PID namespace, so `pidof this` falsely failed in that native arm. The comparison now runs the same chroot and procfs in the matching PID namespace (`--pid host` in the Colima VM). Both focused applet groups pass in the corrected reference and in the guest.

## Reproduce

```sh
make check
scripts/check-step4-install.sh "$ALPINE_ARCHIVE"
scripts/check-step4-kill.sh "$ALPINE_ARCHIVE"
scripts/check-step4-busybox.sh "$ALPINE_ARCHIVE" "$BUSYBOX_SOURCE" "$BUSYBOX_CONFIG"
STEP4_PROFILE=1 scripts/check-step4-busybox.sh "$ALPINE_ARCHIVE" "$BUSYBOX_SOURCE" "$BUSYBOX_CONFIG"
build/pilinux-mac run --store "$INSTALLED_STORE" /sbin/apk --version
build/pilinux-mac run --store "$INSTALLED_STORE" /sbin/apk info
```

## S24 cases left

- Time 1,000 × `busybox true` in one guest shell against the same native loop with the pinned binary; report both times and the ratio.
- Smoke-test first install through the C ABI and guest tar in `:linux`, then reopen and run `apk --version` and `apk info`. Check that the existing step-3 C ABI remains compatible in the chosen hosting.
- Keep the separate 60-minute screen-off service check from [the hosting decision](decisions.md) deferred until the phone is on Wi-Fi.
