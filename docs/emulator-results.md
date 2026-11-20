# Steps 4–7 on the 16 KiB Android emulator

**Stop: StoreFs does not reclaim unlinked objects while the worker is open, or at clean close.** All 100 install/uninstall pairs completed and `apk info -e` confirmed removal each time, but the store grew from 63.6 MiB to **6.32 GiB**. `obj/` went from 121 to **140,523 files**, growing by 1,404 files and roughly 64 MiB per cycle after the first. The clean close reset the journal to zero but left all 140,523 objects on disk. Pool use did not grow after the first cycle. This fails the Step 7 storage gate and needs a reclamation design before rollout; no fix was attempted. Measured: `build/emulator/step4.yGKlyc/cycles.tsv`, `cycle-*.stderr`, `cycle-*-pool.json`, `after-close-sizes.txt`.

The source explains why a clean checkpoint is insufficient: [`unlink` commits the namespace edit](../kernel/src/fs/store/mod.rs) and [`Table::unlink` reduces the link count](../kernel/src/fs/store/ops.rs). Checkpoint syncs and serializes the table, but the [unreferenced-object sweep](../kernel/src/fs/store/data.rs) only runs on open. The sweep removes zero-link nodes before finding unreferenced objects. The next design must preserve unlinked-but-open files and mappings, and only delete bytes once rollback cannot restore the name. Reopen-time reclamation was not measured after the 100-cycle run.

## Setup

AVD `pi-linux-step3-16k`, Android 36.1 ps16k (`BE4B.251210.005`, build 14574095), arm64, 16,384-byte host pages. `MemTotal` was 2,559,792 KiB; the harness configured one eighth, 327,653,376 bytes (~312.5 MiB; 79,993 whole guest frames). No measured workload reached the pool limit. The tests used the Step 3 APK with the results harness changes on top of `3236571`, not the concurrent Step 8 changes. `ui_pid` and the native worker `pid` distinguish main and `:linux`. Each run ended with `adb -s emulator-5554 emu kill` (see `shutdown.txt` in each run); no physical device was used. All timings below are emulator measurements, not phone budget judgments.

## Step 4 — StoreFs and BusyBox

| Case | Measured result | Local evidence under `build/emulator/` |
| --- | --- | --- |
| Writable C ABI bootstrap and VM manifest | **Pass in both hosts.** Seeded BusyBox, musl and the embedded archive with `pl_file_write`; guest tar unpacked the archive. Both raw-store manifests matched the 515-entry VM manifest: `d423d2b25a0ccdf847da27121fc954caab4edfc6733d0b062256e284fc5217ef`. | `step4.Bao94r/{in,service}-bootstrap.json`, `{in,service}.tree` |
| Reopen; `apk --version` and `apk info` | **Pass in both hosts.** Exit 0, matching VM stdout and empty stderr with `apk info` explicitly offline. The first, non-isolated smoke run matched stdout but produced a different DNS warning; DNS is tested separately below. | `step4.Bao94r/{in,service}-apk-*.{json,stdout,stderr}`; first diagnostic `step4.IBDn2G/` |
| Full upstream BusyBox failure parity | **Incomplete: timed out at 900 s.** The first launch never ran the suite because the test APK's foreground-service promotion was refused. The visible-activity rerun ran in `:linux` and produced 135 lines through `PASS: bc ibase`; the last result did not reach the next large `bc` test. Both app processes were alive at timeout. | `step4.Hyamoz/service-suite.{stdout,stderr,pids,exits}`; first launch `step4.CLOyLd/app-logcat.txt` |
| Isolated `bc` parsing pipeline | **Small case passed; full case timed out.** Native produced the upstream digest `465d8c01308d0863b6f5669e8a1c69fb` in 16.66 s; the full guest case didn't complete in 105 s. Two guest threads accumulated CPU across the last 15 s (81→96 s and 57→67 s). The shortened 64-iteration-bound case matched native in 2.70 s guest. This does not establish either a deadlock or full parity. | `step4.wr2gun/bc-*`; the earlier `step4.WtqA6Q/` probe is excluded because its input lacked the closing brace |
| 1,000 × `busybox true` vs native | **Pass, five pairs:** all exits 0 and no guest output. Native real time (s): 0.31, 0.18, 0.19, 0.19, 0.16. `:linux` dispatch to result (s): 1.112, 0.512, 1.008, 0.559, 0.588. Median 0.19 vs 0.588 s, **3.10×**. Native invokes the pinned binary with its musl loader on the same emulator; guest time includes app dispatch but not external polling. | `step4.Hyamoz/{native,service}-true-*` |
| Kill the real worker during the offline Step 4 install | **Pass, one counted recovery trial.** Android exit history confirms SIGKILL while install output was in the spool and the journal had reached 54,189 bytes. Main stayed alive, saved the partial output and reported a disconnect with no guest wait status. In-app `fsck` found zero tail bytes, garbage, torn or missing objects; a new worker reopened and ran `apk info`. This is a smoke trial, not a replacement for the Mac 1,000-kill series. | `step4.z1PEdl/kill-step4*` |

## Step 5 — shared code and threads

- **Pass in main and `:linux`:** the native JNI fixture used distinct writable/executable views, performed 1,000,000 `B` rewrites, observed both valid targets and checked all seven publication pauses, table growth, the old stub and the single-word patch. Evidence: `build/emulator/step4.0r47lP/{in,service}-shared.{stdout,json}`.
- **Pass in main and `:linux`:** the fixed-work contention/TLS/futex fixture matched the native emulator control's output and exit. The separate eight-thread stress was shortened from 600 to **30 seconds requested per run**. Counts are duration-dependent; each run checks its own aggregate atomic count and COW contents rather than matching throughput. The real pool audit checked refcounts and the free heap after both guest runs and found just the 4 KiB root frame. Evidence: `build/emulator/step4.nbb5ma/`, `*-threads.stdout`, `*-stress.stdout`, `*-stress.wall.tsv`, `*-pool.json`.

| Host | Profile wall | Atomic increments / map rounds / fork pairs | Contended kernel-lock sum | Lease drain / stop-to-resume sums | Guest pool peak |
| --- | ---: | --- | ---: | ---: | ---: |
| Main | 31.48 s | 220,247,296 / 860,341 / 26,891 | 8.33 s | 16.45 / 18.31 s | 600 KiB |
| `:linux` | 30.47 s | 212,018,944 / 828,199 / 25,885 | 7.42 s | 16.12 / 17.83 s | 464 KiB |
| Native | see `native-stress.time` | 871,456,256 / 3,404,126 / 106,383 | — | — | — |

The sums can overlap across threads and are not exclusive wall time.

## Step 6 — instruction oracle and app networking

**T1 pass in both app processes.** Each run checked 632 SIMD, 80 vector-memory, 152 SIMD structure, 32 AES, 16 PMULL, 48 SHA-1, 32 SHA-256, 32 SHA-512, 64 CRC32 and 136 LSE comparisons against native, including full register, flag and memory state. The host reported `0xefb3ffff` before enablement (`guest HWCAP=0x3`). [The Android mask](../xlat/caps.c) now exposes only these tested optional classes, still intersected with host detection. **The S24 must confirm them.** In-app T1 evidence: `build/emulator/step4.0r47lP/{in,service}-t1.stdout`. The reviewed network and Step 7 runs used the enabled build; an independent post-enable guest `AT_HWCAP` check was not run.

| Case, both hosts | Measured result | Local evidence under `build/emulator/step4.Bao94r/` |
| --- | --- | --- |
| Native UDP/53 from the actual app sandbox | **Pass.** The link reported `fec0::3`, `10.0.2.3`, `10.0.2.4`. All three returned a successful A response (5 answers; not truncated), and the guest received the same servers in `resolv.conf`. | `{in,service}-network-probe.stdout`, `{in,service}-dns.stdout` |
| Native TCP options, IPv4 and IPv6 | **Allowed.** Nonblocking stream socket creation, `SO_ERROR`, `getsockname`, `SO_KEEPALIVE`, `TCP_NODELAY`, `TCP_CORK`, `TCP_KEEPIDLE`, `TCP_KEEPINTVL`, `TCP_KEEPCNT` succeeded. The guest socket/wait/entropy fixture also passed. | `{in,service}-network-probe.stdout`, `{in,service}-network-fixture.*` |
| Native netlink | **Bind refused as expected.** `NETLINK_ROUTE` socket creation succeeded; `bind` returned `EACCES` (13), so the probe did not send `RTM_GETLINK`. No guest workload needed an interface reply to succeed. | `{in,service}-network-probe.stdout` |
| BusyBox HTTP `wget`, HTTPS curl | **Pass.** Both downloaded the same 4,029,843-byte pinned archive. Main/service app wall: wget 2.185/1.190 s, curl 3.545/1.750 s. | `{in,service}-{wget,curl}.{json,stdout}` |
| `apk update`, `apk add curl` | **Pass.** Update and add output, both signed indexes, `curl` and `libcrypto.so.3` matched the refreshed Alpine VM reference (`build/emulator/network-vm.MMRCN5/`). Main/service app wall: update 4.707/4.844 s, add 5.472/5.680 s. Initial run compared against older mirrors and failed only those index comparisons; both sides used the moved revisions in the final pair. | `{in,service}-{update,add,indexes,curl-bin,crypto-bin}.*`; old comparison `build/emulator/step4.ggDv9c/` |

## Step 7 — packages and goal commands in `:linux`

Workload evidence unless otherwise labeled: `build/emulator/step4.SXNRd6/`. The offline tree and test corpus are the [same VM reference](step7-results.md#rerun-and-device-work); the live curl index uses the updated Step 6 reference.

| Case | Measured result | Evidence file |
| --- | --- | --- |
| Offline `apk add python3 git curl` | **Pass.** Matching install output and normalized 2,215-entry manifest: `98e55c0b82f96ed861126da1a560a287118f58246628c3ec4af817019bb45a22`. | `install.{json,stdout}`, `step7.tree` |
| Python smoke | **Pass.** Thread and subprocess output matched (`2d711642 b'hi\n'`). | `python.{json,stdout}` |
| Python seven-module suite | **Pass.** Same case outcomes over 1,183 tests with 117 skips and exactly the [six named exclusions](../tests/step7-python-ignore.txt). | `tests.{json,stdout,stderr}` |
| Git local install and HTTPS clone | **Pass.** Init, add, commit, log, clean status, and GC matched, including commit `72fbe4987585ccfbe3cd787085d29a557a0e29a7`, tree `16463c060c8acc0288c731e314131a8ef7f62393` and blob `2f6b6280baeba7455d452a55deed31b701c2ffd1`; shallow clone HEAD `b3cbd5bbd7e81436d2eee04537ea2b4c0cad4cdf` and all four objects matched. | `{git,gc,clone}.{json,stdout}` |
| Curl package index | **Pass.** Main index bytes match the refreshed VM file: `23dd61e17fdd6d5798c212891ee2a22cc47f05a8b04088284f23b5831a266b7b`. | `curl.{json,stdout}`, `../network-vm.MMRCN5/native.indexes/` |
| Kill the real worker during the Step 7 install | **Pass, one counted recovery trial.** SIGKILL at 3,844 journal bytes; main reported disconnect with partial spool and no wait status; `fsck` found no problems and a new worker reopened. This tested the Step 3 harness's client-owned spool, not autonomous survival of the client process. | `build/emulator/step4.z1PEdl/kill-step7*` |
| 100 install/uninstall cycles | **Fail: store growth.** All pairs exited 0 without replacing the worker or instance. Retained guest frames stabilized at 720 (2.81 MiB), peak 49.61 MiB. Final store 6.32 GiB; the 275,500-byte guest APK log alone cannot explain it. See stop at top. | `build/emulator/step4.yGKlyc/cycles.tsv`, `after-close-sizes.txt` |
| Python startup | **Measured:** five fresh-instance/same-instance pairs: median open **17.68 ms**, first `python3 -c pass` **514.16 ms**, second **1,110.38 ms**. Timing is around JNI spawn/wait. The separate profiled pair saw zero image hits and one validation miss. The second samples are not cache hits; this is not an S24 budget decision. | `startup-{1,2,3,4,5,profiled}-*.json`, `startup.memory.json` |

Code columns are emitted MiB, not RSS. Instance totals deduplicate shared arenas and include retained idle arenas. Guest pool includes page tables and cached file frames, not code.

| Profiled workload | Guest command wall | Peak largest PID code MiB | Peak instance code MiB / slots | Peak arenas | Guest pool peak MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| Offline apk add | 3.71 s | 3.54 | 3.82 / 22,752 | 3 | 49.15 |
| Python startup pair | 0.517 / 1.066 s | 6.05 | 6.05 / 37,006 | 1 | 5.90 |
| Python smoke | 0.842 s | 10.14 | 10.62 / 66,937 | 2 | 13.13 |
| Git init through status | 0.374 s | 2.70 | 3.78 / 20,670 | 3 | 2.74 |
| Git gc | 0.172 s | 2.93 | 4.34 / 23,623 | 4 | 2.97 |
| HTTPS clone | 1.60 s | 8.38 | 13.31 / 79,190 | 5 | 9.09 |
| Curl index | 1.12 s | 7.88 | 8.33 / 51,897 | 2 | 6.65 |
| Seven-module Python suite | 321.02 s | 24.17 | 27.94 / 168,043 | 5 | 65.70 |

The full event streams and derived per-PID peaks are `*.mem.tsv` and `*.memory.json`; revocation and kernel-lock sums are in `*.wall.tsv`. The highest observed workload pool use was 65.70 MiB, below the ~312.5 MiB limit.

## Verification and remaining work

`make check` passed (including 36 Rust tests, Mac native instruction and cache checks, C ABI tests and Android cross-build). Device gates above were run separately. Reproduce with `scripts/check-step4-emulator.sh ARCHIVE [VM_SUITE_RUN]` (default suite, or `STEP4_FOCUS=1` for the `bc` pipeline), `EMU_ORACLES_ONLY=1`, `EMU_NETWORK_ONLY=1 EMU_NETWORK_REFERENCE=...`, or `EMU_PHASE=stress|step7|kill|cycles`. Refresh a moved Step 6 VM reference with `scripts/emulator-network-vm.sh ARCHIVE OUT`; set `EMU_CURL_INDEX` to its main index when comparing Step 7 over HTTPS.

- **Still open on emulator (not S24-only):** full BusyBox parity did not finish within the allowance; the storage gate needs a design and a clean 100-cycle rerun. Post-enable guest auxv/absent-class checks and a larger real-worker kill sample were not run. The direct DNS probe checked A answers, not AAAA, TCP fallback, or link changes; no packet trace was collected. The Step 6 100 MiB EVP check/census has the existing Mac evidence only.
- **S24-only:** confirm Android HWCAP/guest `SIGILL` handling on the physical CPU; rerun the hosting checks and the full ten-minute T2 stress; take native/guest startup and crypto timing-budget measurements on the phone, including same-instance Python startup, and repeat code, pool and lease profiles. Check Wi-Fi/mobile/VPN/Private DNS behavior and active-network transitions on the phone; run the 60-minute screen-off `:linux` check when the S24 is on Wi-Fi. Rerun package parity and worker recovery on the S24 after the store design is resolved.
