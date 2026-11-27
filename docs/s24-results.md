# The deferred S24 cases

**Run on 2026-11-23 in two sessions with the phone; everything on the lists has run except a full 60-minute screen-off check (four starts, the longest 33 minutes; the phone was in use or unplugged each time).** One case does not pass: one Python test of 1,183 fails on a 1 ms timing tolerance. Nothing needed a design change.

- **Step 1.** T1 with crypto, LSE and SIMD passes in both processes; guest `AT_HWCAP` equals the tested mask; SHA3, SM4 and SVE raise guest `SIGILL`. `CNTFRQ_EL0`/`CNTVCT_EL0` pass on every core, so **the vDSO is now advertised on Android** and its fixtures pass.
- **Step 4.** Bootstrap and manifest, `apk`, BusyBox suite with the VM's 13 failures (653 s), 1,000 × `busybox true` at 0.85× native, kill of the real worker.
- **Step 5.** Dual view, `B` patch stress, publication; thread fixture; ten-minute stress with the pool audit.
- **Step 6.** DNS, socket options, netlink, `wget`, `apk update`, `apk add curl`, `curl` over HTTPS, 100 MiB hash, EVP at 0.93–1.79× native.
- **Step 7.** Install tree, Python smoke, Git ids, clone, curl index, kill during install, 100 install/uninstall cycles with the store flat. **`python3 -c pass` takes 212–250 ms cold and 193–228 ms on the second start, against the 1 s budget.** The seven-module suite: 1,182 of 1,183 outcomes equal; `test_timerfd_ns_TFD_TIMER_ABSTIME` fails about one run in ten ([why](#the-one-python-difference)).
- **Step 8.** All of the user's tools work. **`go build` fits the 889 MiB pool (peak 349 MiB) and takes 200–246 s;** `go test` 211–218 s, `cargo test` 8.8 s, `cargo build` 6.9 s, `npm install` 15.8 s, `node -e` 0.8 s, `gh` 0.8 s, `uv` 0.18 s, `rg` and `jq` 0.07 s.
- **`bc` pipeline.** 5.1× native at the reduced bound and 10.1× at the full one: the emulator's 84× is not what the phone does.
- **The user's Astro blog (2026-11-27, [7b](#7b-the-users-astro-blog-2026-11-27)).** `pnpm install` 160 s and `pnpm build` 325 s on the phone, with a 1.5 GiB guest pool for that run; all 91 images and every script and stylesheet byte-identical to the native build.

**Three things about hosting that were not on the list:**

- With the user's apps open, Android killed both idle test processes for memory **within seconds** of a command, not after minutes ([below](#android-killed-both-idle-processes-for-memory-within-seconds)).
- `:linux` runs the eight-thread fixture at **a quarter** of the rate of the app process with its activity visible, whether `:linux` is behind that activity or a foreground service ([Scheduling](#scheduling-of-the-two-processes)).
- Go is the one tool that is slow enough to matter: three to four minutes for a small program, 4 to 8 times the Mac guest.

**Since this run:** much of the lock wait that the Go and `bc` profiles show turned out to be futile wake-ups, and they are removed ([kernel-wakeups.md](kernel-wakeups.md): −9% for `go build` and −25 to −30% for the `bc` pipeline on the Mac; on this phone −12% for `go build`, −13% for `go test` and −24% for `bc`, [On the S24](kernel-wakeups.md#on-the-s24)). None of the numbers on this page include that change. What remains of the lock wait is in [kernel-lock.md](kernel-lock.md).

## Device and method

| | |
| --- | --- |
| Phone | Samsung S24 (SM-S9210), Snapdragon 8 Gen 3, the user's daily phone |
| Build | Android 17 (SDK 37), `samsung/e1qzhx/e1q:17/CP2A.260605.016/S9210ZHS6EZJ1` |
| Host pages / `MemTotal` | 4 KiB / 7,283,244 kB |
| Guest pool | 932,255,232 bytes (889 MiB), one eighth of `MemTotal`; 4 guest CPUs (the default) |
| Link | wireless adb over Tailscale; the app's active network was Wi-Fi with the Tailscale VPN up, Private DNS off |
| Code | main at `2f171d1` and later (page-granular code invalidation, vDSO, orphan reclamation, shared file mappings) |

- **Driver.** `scripts/check-s24.sh SERIAL ARCHIVE PHASE` runs one phase per call from the test package's own empty data directory (`pm clear` of the test package, then the C ABI bootstrap). It reuses the emulator phase scripts of [emulator-results.md](emulator-results.md); what differed between the two devices became a parameter (native directory, stress duration, host page size).
- **How a command is hosted.** A phase asks for a visible activity. In the morning the driver gave it one while the phone was awake, unlocked and showing the launcher (oracles, capabilities, kill, 30 s stress, network); from Step 7 on, and for the whole afternoon, the main process ran every request as a foreground service (`LocalForeground`) and bound `:linux` from there, with nothing on the screen. `:linux` itself is held as a foreground service for the length of a phase. The two states schedule differently, see [Scheduling](#scheduling-of-the-two-processes).
- **Power.** The brief said the phone was on the charger. In the morning it was not until 12:24 (34% falling to 25%), and it was unplugged again at 13:08; the long runs were held back and the short cases of every step came first. In the afternoon it was on the charger from 15:00 to 18:13 and everything from the Step 8 binaries to the BusyBox suite ran in the order the user gave; the unplugging at 18:13 ended the last screen-off run.
- **Two sessions.** 11:50–13:10, until the phone left its Wi-Fi (adb dropped, cleanup at 13:34), and 14:58–18:14. The app was installed again for the second session.
- **The phone.** No setting was changed, no other package was touched, no sound was played. See [The phone now](#the-phone-now).
- **Evidence** is local under `build/s24/` (not in git), one directory per phase call, named below.

## 1. Instruction oracle, counter and vDSO

**All pass in the app process and in `:linux`.** Evidence: `build/s24/oracles.rEfDgq/`, `caps.vKTwVo/` (before the vDSO), `caps.RyMJut/` (after).

| Case | S24 result | Mac | 16 KiB emulator |
| --- | --- | --- | --- |
| T1 native comparisons (registers, flags, memory) | **Pass, both processes, the same counts:** 224 integer, 112 FP, 1,024 SIMD, 128 memory, 80 vector memory, 16 PC-relative, 32 ordered, 48 system register, 24 barrier, 32 hint, 152 structure, 32 AES, 16 PMULL, 48 SHA-1, 32 SHA-256, 32 SHA-512, 64 CRC32, 136 LSE | pass (`make check`) | pass |
| Host and guest `HWCAP` | host `0xefbfffff`, guest `0x2001fb` (FP, AdvSIMD, AES, PMULL, SHA-1, SHA-2, CRC32, LSE, SHA-512) | — | host `0xefb3ffff` |
| Guest `AT_HWCAP` read from the initial auxv | **`00000000002001fb` in both processes**, equal to the mask T1 printed | same fixture, `make check` | not run there |
| Classes outside the mask: SHA3 `EOR3`, SM4 `SM4E`, SVE `CNTD` | **Guest `SIGILL` (wait status 4) for all three in both processes;** the host process kept its PID and ran the next command on the same open instance | exit 132 | not run there |
| Dual view, 1,000,000 `B` rewrites, publication pauses | **Pass, both processes:** both targets seen (about 140 M and 139 M times), table growth, seven pauses, odd epoch not cached, old stub valid, one `B` patched | pass | pass |
| T1 duration | 32.8 s in the app process, 75.5 s in `:linux` (one `fork` of the app process per comparison) | — | under 45 s |

**Enabling the HWCAP classes on Android after the emulator run was right:** the S24 confirms every class, and SHA3 is the proof that a class the host has but the guest is not told about is refused by the translator and not run.

### Counter

`tests/counter-native.c` runs in the app (JNI, no translator): it pins the thread to each core in turn, reads `CNTFRQ_EL0`, checks that `CNTVCT_EL0` never steps back from one core to the next, and compares tick deltas with `CLOCK_MONOTONIC` over three 10 ms sleeps per core.

| Process | Cores pinned | `CNTFRQ_EL0` | Largest difference between ticks and `CLOCK_MONOTONIC` over a 10 ms sleep |
| --- | ---: | ---: | ---: |
| App (activity visible) | 8 of 8 | 19,200,000 Hz on every core | 1,563 ns (24 sleeps) |
| `:linux` | 7 of 8 (core 7 is outside its cpuset, `EINVAL`) | 19,200,000 Hz | 1,720 ns (21 sleeps) |

The difference is the two clock reads around each counter read, not drift. The translated counter fixture (`tests/vdso-counter.S`) also exits 0 in both processes. The Mac reference is 1 GHz with the same agreement ([perf-results.md](perf-results.md#follow-up-clock-reads-from-the-guest-vdso)); 19.2 MHz gives the guest clock a 52 ns step.

### vDSO

The loader now advertises the vDSO on Android (`2f171d1`). Before and after, on the same fixtures:

| Fixture, both processes | Before (`caps.vKTwVo`) | After (`caps.RyMJut`) |
| --- | --- | --- |
| `vdso-clock`: finds the versioned exports through `AT_SYSINFO_EHDR`, checks five clocks, `gettimeofday` and `clock_getres` against the syscalls, the fallback, and that vvar cannot become writable | exit 1 at discovery (no `AT_SYSINFO_EHDR`) | **passed** |
| `vdso-musl` (Alpine `cc`, dynamic): 1,024 monotonic `clock_gettime` calls | `passed (vDSO absent)` | **`passed (vDSO present)`** |

- Not measured on the phone: the count of `clock_gettime` syscalls with and without the vDSO (the Mac counted 1,024 against 0 with `--strace`, which the app has no switch for), and the effect on a Go build with the vDSO disabled.
- One consequence for the tests: the idle pool of an instance now holds two frames, the root and the vvar page (8,192 bytes), where the emulator runs had 4,096. The audit already allowed for it; the script's expected number was updated (`88250cb`).

## 2. Step 4

| Case | S24 result | Mac | 16 KiB emulator | Evidence in `build/s24/` |
| --- | --- | --- | --- | --- |
| Bootstrap through `pl_file_write` and guest `tar`, both processes | **Pass.** 515-entry manifest `d423d2b2…17ef` in both, equal to the VM. App 0.50–0.65 s, `:linux` 0.73–0.79 s from dispatch to result (three runs each) | same hash | same hash | every phase directory, `{in,service}.tree` |
| Reopen, `apk --version`, `apk info` | **Pass, both processes:** stdout equal to the VM, empty stderr. Reopen 10–33 ms, each command 40–52 ms | pass | pass | `caps.RyMJut/{in,service}-apk-*` |
| 1,000 × `busybox true` in one shell, `:linux`, against the same loop natively (adb shell, pinned BusyBox and musl loader) | **Pass, 0.85× native by medians** (5.07 s guest, 5.98 s native; five pairs, all exit 0). Pairs, native/guest s: 6.07/5.36, 5.98/4.66, 6.05/5.26, 2.17/2.47, 5.71/5.07. A second set in the afternoon gave the same medians, 5.98 and 5.06 s (1.97/3.19, 3.17/5.06, 6.08/4.72, 5.98/5.14, 6.31/5.32) | — | 0.19 / 0.588 s, 3.10× | `busybox.rWAxqy/`, `busybox.m0Mtds/` `{native,service}-true-*` |
| Kill of the real worker during the offline Step 4 install | **Pass.** `SIGKILL` (exit record: `SIGNALED`, status 9) 271,600 journal bytes into the install; main lived, kept the partial output (184 bytes) and reported `service disconnected` with no wait status; `fsck`: 0 tail bytes, 200 garbage objects removed, 0 torn, 0 missing; a new worker opened in 42 ms and ran `apk info` | 1,000 kills | one trial | `kill.F8R06q/kill-step4*` |
| BusyBox upstream suite, failure parity, `:linux` | **Pass.** The same 13 distinct failures as the VM; 897 passes, 25 skipped, 1 untested; 653.0 s. (A morning attempt on battery was stopped in the first large `bc` test.) | 13 failures on both sides | 13, in 1,152 s | `busybox.m0Mtds/service-suite.*` |

- **`busybox true` is slow natively on this phone, not fast in the guest.** A native `fork` and `exec` of the pinned binary costs 6 ms here (4.9 s of the 6.0 s is system time) against 0.19 ms on the emulator and 2.0–3.4 ms in the Step 2b runs on this same phone. The guest pays 5 ms per run; on the emulator it paid 0.6 ms. The fourth pair shows both arms 2.5 times faster for a moment, so the phone's own state (it was discharging at 30% and in use) moves the numbers more than the translator does. The 5× budget is met with a wide margin; the absolute 5 ms is the number to keep for short commands.
- The kill script needed one change for current main: `pl_close` now seals a short journal instead of emptying it, so the script counts 1,000 bytes from the sealed length (`d46f799`).

## 3. Step 5

| Case | S24 result | Mac | 16 KiB emulator | Evidence in `build/s24/` |
| --- | --- | --- | --- | --- |
| Dual view, `B` patch stress, publication | **Pass in both processes** (section 1) | pass | pass | `oracles.rEfDgq/{in,service}-shared.stdout` |
| Contention, TLS and futex fixture against native | **Pass in both processes:** output and exit equal to the native run on the phone | pass | pass | `stress.MwzLNX/*-threads.stdout` |
| Eight-thread stress, 30 s, both processes, with the pool audit | **Pass in both.** Each run checks its own atomic count and copy-on-write contents; the audit found every reference consistent and two frames left (root and vvar) | — | pass at 30 s | `stress.MwzLNX/` |
| Eight-thread stress, 10 minutes, `:linux`, with the pool audit | **Pass.** Exit 0 after 600 s: 607,035,904 checked increments, 2,371,234 map/unmap rounds, 74,106 fork/wait pairs; the audit found every reference consistent and two frames left (root and vvar) | pass: 4,379,019,008 / 17,105,543 / 534,553 | not run | `stress.NOLOmj/` |

30 s run, activity visible:

| Arm | Atomic increments / map rounds / fork pairs | Profile wall | Contended kernel-lock sum | Lease drain / stop-to-resume sums | Stops | Guest pool peak |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Native (adb shell) | 111,854,080 / 436,930 / 13,660 | 30.63 s (56.5 s system) | — | — | — | — |
| App process | 105,000,960 / 410,160 / 12,821 | 31.69 s | 5.76 s | 14.92 / 17.08 s | 455,935 | 392 KiB |
| `:linux` | 26,576,128 / 103,813 / 3,248 | 33.28 s | 6.33 s | 16.45 / 18.27 s | 116,094 | 328 KiB |

Ten-minute run, `:linux` as a foreground service (afternoon, on the charger):

| Arm | Atomic increments / map rounds / fork pairs | Profile wall | Contended kernel-lock sum | Lease drain / stop-to-resume sums | Stops | Guest pool peak |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Native (adb shell), 30 s | 116,538,880 / 455,230 / 14,230 | 30.07 s (50.5 s system) | — | — | — | — |
| `:linux`, 600 s | 607,035,904 / 2,371,234 / 74,106 | 602.90 s | 121.40 s | 321.76 / 358.84 s | 2,649,267 | 524 KiB |

Per second that is 1.01 M increments in `:linux` against 3.88 M natively (26%) and 7.3 M for the Mac guest. The stops cost 135 µs each from request to resume (19 µs on the Mac).

- **In the app process the guest does 94% of the native work** (30 s run). Native spends its time in the phone's kernel (`mmap`, `fork`: 56.5 s of system time over eight threads); the guest does those in its own kernel. On the emulator the same guest did a quarter of native.
- **`:linux` did a quarter of the app process in the same phase, and the same rate again in the ten-minute run:** 0.89 M increments per second behind a visible activity, 1.01 M as a foreground service, against 3.5 M in the app process. It is the same library and the same fixture; the difference is where Android lets each process run ([Scheduling](#scheduling-of-the-two-processes)). The sums overlap across threads and are not wall time.

## 4. Step 6

**All pass in both processes.** Evidence: `build/s24/network.e15ra4/`; VM reference refreshed the same hour, `build/s24/network-vm/` (indexes `v3.24.4-159-gd76eb1f5547` and `v3.24.4-158-g75e10f2ea64`; the pinned package versions were still there).

| Case | S24 result (app / `:linux`) | Mac | 16 KiB emulator |
| --- | --- | --- | --- |
| Active-link DNS servers as the app sees them | `100.100.100.100` and `fd7a:115c:a1e0::53`: the Tailscale VPN's resolver, not the Wi-Fi router's. The guest's `resolv.conf` holds the same two | `1.1.1.1` given by hand | `fec0::3`, `10.0.2.3`, `10.0.2.4` |
| Native UDP/53 from the app sandbox | **Pass:** both servers answer an A query (5 answers, not truncated), IPv4 and IPv6 | — | pass |
| Native TCP options, IPv4 and IPv6 | **Allowed:** nonblocking socket, `SO_ERROR`, `getsockname`, `SO_KEEPALIVE`, `TCP_NODELAY`, `TCP_CORK`, `TCP_KEEPIDLE`, `TCP_KEEPINTVL`, `TCP_KEEPCNT` | Darwin mappings | allowed |
| Native netlink | `NETLINK_ROUTE` socket opens, `bind` is refused with `EACCES` (13), as on the emulator; no workload needed a reply | not used | same |
| Guest network fixture (UDP, TCP, Unix pairs, masked waits, `getrandom`) | **Pass** | pass | pass |
| BusyBox HTTP `wget` | **4,029,843 identical bytes**, 19.8 / 18.4 s | identical | 2.2 / 1.2 s |
| `apk update` | **Output and both signed indexes equal to the VM**, 9.6 / 3.2 s | identical | 4.7 / 4.8 s |
| `apk add curl` (pinned versions) | **Output, `curl` and `libcrypto.so.3` equal to the VM byte for byte**, 33.4 / 39.7 s | identical | 5.5 / 5.7 s |
| `curl` over HTTPS | **4,029,843 identical bytes**, 17.6 / 39.4 s | identical | 3.5 / 1.8 s |
| OpenSSL SHA-256 of 100 MiB | **`3f30a318…9ddf` in both**, equal to native on the phone and to the Mac | same digest | not run |

- **The download times are the phone's link, not the guest.** Android's own `curl` in the adb shell fetched the same file right after the phase in 62.96 s (`native-android-curl.txt`). The phone was on a Wi-Fi network away from the Mac with the VPN up.
- **VPN case covered, by accident:** raw guest DNS to the VPN's resolver works over UDP in both address families. Still not checked: AAAA answers, truncation and TCP retry, mobile data, Private DNS on, and a change of the active network during a command.

EVP budget (3×), the same ELF and `libcrypto.so.3` on both arms, native through the musl loader in the adb shell, medians of three, digests and tags equal in every pair (`evp.tsv`):

| Workload | Native on the S24 | App process | `:linux` | Mac guest / native VM |
| --- | ---: | ---: | ---: | ---: |
| SHA-256, 2 GiB | 1.011–1.020 s | 1.116 s, **1.10×** | 0.946 s, **0.93×** | 1.00× |
| AES-128-GCM, 4 GiB | 0.760–0.765 s | 0.977 s, **1.28×** | 1.359 s, **1.79×** | 1.20× |

## 5. Step 7

All in `:linux`, hosted as a foreground service (the user had another app in front). Evidence: `build/s24/step7.kScOTu/` unless named.

| Case | S24 result | Mac | 16 KiB emulator |
| --- | --- | --- | --- |
| Offline `apk add python3 git curl` | **Pass.** Output equal to the VM; 2,215-entry manifest `98e55c0b…5a22`, the VM's. 2.54 s (2.64 s in the kill control) | same hash, 1.69 s; VM 0.38 s | same hash, 3.71 s |
| Python smoke (imports, thread, subprocess) | **Pass:** `2d711642 b'hi\n'`, 1.04 s | pass | pass, 0.84 s |
| Seven-module Python suite | **One difference in 1,183 tests.** 117 skips and 1,182 outcomes equal to the VM; `test_os.TimerfdTests.test_timerfd_ns_TFD_TIMER_ABSTIME` fails on a 1 ms tolerance ([below](#the-one-python-difference)). 235.8 s (`step7.HLjNsP/`) | 1,183 tests, 117 skips, same outcomes | same, 321 s |
| Git init, add, commit, log, status; gc | **Pass:** commit `72fbe498…29a7`, tree `16463c06…2393`, blob and post-gc object set equal to the VM; 0.49 s and 0.57 s | same ids | same ids |
| HTTPS shallow clone | **Pass:** HEAD `b3cbd5bb…4cdf` and the same four objects, 1.91 s | same | same, 1.60 s |
| Curl package index over HTTPS | **Pass:** bytes equal to the VM's main index fetched the same hour (`ef12e143…001e`), 1.36 s | byte equal | byte equal, 1.12 s |
| Kill of the real worker during the Step 7 install | **Pass.** `SIGKILL` 11,265 journal bytes into the install; main kept the partial output and reported the disconnect; `fsck`: 0 tail, 1 garbage object, 0 torn, 0 missing; reopen in 66 ms (`kill.F8R06q/kill-step7*`) | 1,000 kills | one trial |
| 100 install/uninstall cycles of Python, Git and curl, one worker and instance | **Pass, flat.** From cycle 1 to cycle 100: 122 objects, 36,601,080 payload bytes, 37,012 KiB allocated, unchanged. Whole store 37,319–45,395 KiB with the bounded journal (0.14–8.33 MB); after close 37,931 KiB with a 587,879-byte sealed journal. Retained pool 2.82 MiB throughout, high-water 49.63 MiB. About 8 minutes (`cycles.LJYRqi/cycles.tsv`) | — | the same 122 objects and 36,601,080 bytes |

### `python3 -c pass` against the 1 s budget

**Met with a wide margin: 250 ms cold, 228 ms on the second start (medians of five).** Fresh instance for each pair, no image-cache hit in either start (the profiled pair counts zero hits and one validation miss, as on the Mac), timed around JNI spawn and wait.

| | Open | First `python3 -c pass` | Second, same instance |
| --- | ---: | ---: | ---: |
| S24, five pairs | 42.6–67.0 ms, median 52.9 | 221.7–308.5 ms, **median 249.6** | 176.1–272.0 ms, **median 227.8** |
| S24, five more pairs in the afternoon (`step7.HLjNsP/`) | 53.8–77.6 ms, median 56.3 | 204.4–294.4 ms, **median 212.0** | 179.8–205.8 ms, **median 192.6** |
| Mac | 33.6 ms | 65.0 ms | 60.8 ms |
| Emulator, clean reopen | 18.9 ms | 585.6 ms | 551.1 ms |

Open plus the first start is about 0.30 s. The decision of 2026-11-20 said to design a per-file translation cache only if the S24 missed 1 s: **it does not miss, so that design is not needed for Python startup.** These were taken with `:linux` as a foreground service, which is the slower of the two hosting states (below).

### Code memory, pool and leases

One profiled run per workload. Columns as in [emulator-results.md](emulator-results.md#step-7--packages-and-goal-commands-in-linux): emitted code, not RSS; the pool includes page tables and cached file frames.

| Workload | Guest command wall | Largest PID code MiB | Instance code MiB / slots | Arenas | Guest pool peak MiB | Stops / drain sum |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Offline apk add | 2.54 s | 3.55 | 3.84 / 22,836 | 3 | 49.17 | 0 |
| Python startup pair | 0.290 / 0.274 s | 6.06 | 6.06 / 37,092 | 1 | 5.91 | — |
| Python smoke | 1.04 s | 10.15 | 10.64 / 67,010 | 2 | 13.16 | 4 / 24 µs |
| Git init through status | 0.49 s | 2.73 | 3.88 / 21,110 | 3 | 2.77 | 0 |
| Git gc | 0.57 s | 2.95 | 4.38 / 23,834 | 4 | 2.98 | 0 |
| HTTPS clone | 1.91 s | 8.39 | 13.35 / 79,500 | 5 | 8.91 | 1 / 168 µs |
| Curl index | 1.36 s | 7.89 | 8.35 / 51,999 | 2 | 6.68 | 0 |
| Seven-module Python suite | 235.8 s | 24.17 | 32.45 / 195,610 | 5 | 61.73 | 72,270 (3,896 with a runner) / 0.55 s |

The code and pool figures of the short workloads are within 1% of the Mac's and the emulator's, as they should be: they count guest pages and emitted bytes, not time. The suite differs a little (32.5 MiB of code in the instance against 27.9, pool 61.7 against 71.4 MiB). The 256 MiB floor and the 1/8 rule stand for Step 7. Lease drain in the suite summed to 0.55 s of 242 s sampled (0.2%), longest 5.3 ms: the lease protocol stays as decided.

### The one Python difference

`test_timerfd_ns_TFD_TIMER_ABSTIME` reads `CLOCK_REALTIME`, arms a timerfd one second ahead of that reading, reads the timer back and requires the remaining time to be within 1 ms of one second. In the suite the phone measured 1,095,573 ns. **It is the time the three calls take, not a wrong clock:**

- Run alone in ten fresh interpreters in the same store, the test passed nine times and failed once (`build/s24/run.*`, the later one).
- A probe in the same store (`build/s24/clockdiag.py`, 3,000 samples per clock): the vDSO clock and the `clock_gettime` syscall never disagree in order; a syscall read lands 10 µs after the vDSO read before it and 14 µs before the one after it, for `CLOCK_REALTIME` and `CLOCK_MONOTONIC`.
- 300 warm repetitions of the test's three calls: the timer's remaining time differs from the elapsed time around the calls by 3 µs (median); the calls take 30 µs at the median, 87 µs at the 99th percentile and 0.86 ms at worst.

So a warm call sequence is far inside the tolerance and a cold one (first use of those paths in a new interpreter, on a core of the foreground set) is sometimes just outside it. The Mac and the emulator passed this test. It is not on the list of exclusions; whether to exclude it, accept it, or look at the cold path is for the user.

## 6. Step 8, the user's tools

**All pass, and Go fits: `go build` peaks at 349 MiB of the 889 MiB pool and takes 200–246 s.** `:linux` as a foreground service, one store per session, toolchains installed offline from the signed snapshot of [step8-results.md](step8-results.md) (the same package bytes as the Mac and the VM). Each timed command opens the instance, runs and closes it; the times are spawn to exit, the open is separate (23–180 ms). Medians of three quiet runs unless said. Evidence in `build/s24/`: `step8.7d8rGo/` and `step8.1SDAEA/` (morning: Node, installs, `cargo build`), `step8.yhXzId/` (the four static binaries), `step8.9KGlMI/` (`cargo test`, Go).

| Check | S24 result | S24 time | Native on the S24 | Mac guest (latest in its page) | VM native |
| --- | --- | ---: | ---: | ---: | ---: |
| `jq` filter | pass, `42`, equal to native | 0.064 s (0.059–0.065) | 0.01 s | 0.014 s | 0.004 s |
| `rg` search | pass, `1:alpha 42`, equal to native | 0.073 s (0.071–0.091) | under 0.01 s | 0.031 s | 0.001 s |
| `uv --version` (musl) | pass, `uv 0.9.16`, equal to native | 0.176 s (0.175–0.186) | 0.01–0.02 s | 0.077 s | 0.004 s |
| `gh --version` | pass, `2.83.2`, equal to native | 0.81 s (0.81–0.86) | 0.07–0.12 s | 0.26 s | 0.03 s |
| `node -e` | pass, prints `6` | 0.80 s (0.79–0.89) | — | 0.24 s | 0.03–0.05 s |
| V8 optimize/deoptimize | pass, `optimize, deoptimize, optimize: 42` | 1.19 s (1.17–1.23) | — | 0.51 s | 0.03 s |
| `npm install` | pass, `added 3 packages in 13s` | 15.8 s (one profiled run) | — | 2.96 s | 0.36 s |
| `npm test` (staged dependencies) | pass | 10.65 s (10.2–11.1) | — | 4.7 s | 0.17–0.19 s |
| `go version` | pass, `go1.26.11 linux/arm64` | 0.20 s (one run) | — | 0.10 s with open and close | 0.007 s |
| `go build` and run, cold cache | **pass, `hello step8`** | **199.7 s profiled, 246.3 s quiet** (one each) | — | 31.8–39.7 s | 3.8–4.5 s |
| `go test`, cold cache | **pass, `TestLoopback` and `TestAsyncPreemption`** | **210.5 s profiled, 217.9 s quiet** (one each) | — | 48.3 s | 5.4 s |
| `rustc --version`, `cargo --version` | pass, 1.96.1 | 0.62 s (one run) | — | 0.26 s | 0.03 s |
| `cargo new` | pass | 0.40 s (two profiled runs) | — | 0.18 s | 0.01 s |
| `cargo build` and run | pass, prints `rust: 42` | 6.86 s (one profiled run) | — | 1.55–2.2 s | 0.18 s |
| `cargo test` | pass, `adds_inputs ... ok` | 8.81 s (8.51–9.10) | — | 2.19 s | 0.18 s |
| `apk add nodejs npm` / `go` / `rust cargo` | pass | 3.15 s / 5.96 and 10.96 s / 7.26 and 7.80 s | — | 2.18 / 6.18 / 5.60 s | 0.42 / 1.30 / 1.78 s |

- **Native arm.** Only the four static binaries can run natively on Android (from the adb shell, same files). The shell's `time` has 10 ms steps, so their ratios are rough: the guest costs 50–170 ms more than native for the three small tools and 0.7 s more for `gh`. Node, Go and Rust are Alpine packages behind a musl loader path Android does not have: absolute times only.
- **Go is the slow one: 4 to 8 times the Mac guest, 39 to 65 times the VM.** The profile of `go build` attributes 108 s of 200.6 s sampled to translated code, 46.6 s to waiting for the kernel lock, 15.3 s to translation and 12.9 s to the translator lock. The other tools are 2 to 5 times the Mac guest (the installs 1.0 to 1.8).
- **Heat.** The battery went from 35 to 42.5 °C during the four Go runs, on the charger. The quiet build was slower than the profiled one before it (246 against 200 s); I did not separate throttling from other causes.
- `npm install` includes the registry over a link that was slow that hour (section 4); its profile attributes 7.2 s to translated code and 3.8 s to translation of 16.6 s sampled.

Profiled runs (one each). The memory profile of a build keeps totals only, so the code columns are empty there:

| Workload | Largest PID code MiB | Instance code MiB | Guest pool peak MiB | Whole-arena flushes | Invalidations by page (pages / blocks) | Stops / drain sum |
| --- | ---: | ---: | ---: | --- | --- | ---: |
| `jq` | 1.19 | 1.65 | 1.9 | — | — | 0 |
| `rg` | 2.43 | 2.90 | 2.4 | — | — | 0 |
| `uv --version` | 13.04 | 13.50 | 5.2 | — | — | 0 |
| `gh --version` | 20.01 | 20.47 | 31.3 | — | — | 109 / 6.6 ms |
| `node -e` | 22.47 | 22.94 | 29.8 | 0 | 7 / 323 | 3,243 / 4.6 ms |
| V8 optimize/deoptimize | 31.99 | 32.45 | 34.9 | 1, arena full | 14 / 299 | 3,254 / 5.3 ms |
| `npm install` | 31.99 | 32.49 | 73.3 | 8, arena full | 241 / 6,228 | 8,751 / 0.39 s |
| `npm test` | 31.99 | 70.20 | 71.0 | 4: 2 arena full, 2 shared after fork | 188 / 7,638 | 15,395 / 0.38 s |
| `go version` | 4.23 | 4.70 | 8.4 | — | — | 13 / 1.1 ms |
| **`go build`** | — | — | **349.0** (18,454 mapped TmpFs pages) | — | — | 8,639 / 3.7 s |
| **`go test`** | — | — | **345.1** (20,192 mapped TmpFs pages) | — | — | 12,200 / 5.9 s |
| Rust and Cargo versions | 17.84 | 21.54 | 40.1 | — | — | 5 / 0.2 ms |
| `cargo new` | 7.16 | 7.92 | 13.0 | — | — | 4 / 0 |
| `cargo test` | — | — | 131.9 | — | — | 3,094 / 0.12 s |
| The three installs | 3.5–3.7 | 3.8–6.9 | 49.1–50.3 | 0 | 0 | 0–1 |

- **Go fits the S24's default pool with room: 349 MiB is 39% of 889 MiB.** The Mac measured 331 MiB for the build and 395 MiB for the test at the same cap; the phone's test peak is lower (345 MiB), one run each. The 312 MiB of a 2.5 GiB device would still fail, as on the Mac.
- **The 32 MiB arena fills on the phone as on the Mac** (decision U3 waited for this): `npm install` took 8 whole flushes for a full arena (9 on the Mac) and none for a write to code; page invalidation works the same (241 calls, 6,228 blocks). The pool peaks match the Mac's (73 against 65 MiB for `npm install`, 132 against 132 MiB for `cargo test`).
- `npm install` has one profiled run and no quiet ones (the driver's case list took it for an install; fixed since).

## 7. The `bc` pipeline: emulator or real?

**The emulator. On the phone the pipeline costs 5 times native at the reduced bound and 10 times at the full one,** next to the Mac's 7.7 and far from the emulator's 72 to 84. `bc | bc | md5sum` from the BusyBox suite, `:linux` as a foreground service against the same pipeline natively in the adb shell (pinned BusyBox and musl loader), one profiled run each. Evidence: `build/s24/bc.gdxADy/` (reduced), `build/s24/bc.l9FpKH/` (full).

| Bound | Native on the S24 | `:linux` | Guest / native | Mac | 16 KiB emulator |
| --- | ---: | ---: | ---: | ---: | ---: |
| Reduced (4,096) | 1.86 s | 9.42 s | **5.1×** | — | 0.70 / 50.75 s, 72.5× |
| Full (65,536) | 30.23 s | 304.3 s | **10.1×** | 10.13 / 77.56 s, 7.7× | 10.75 / 906.05 s, 84.3× |

- Both digests equal native; the full one is the upstream digest `465d8c01…9fb`.
- **Where the full run goes** (305.1 s sampled): 127.3 s translated code, 90.2 s waiting for the kernel lock, 69.0 s other kernel work, 4.0 s store I/O, no stop at all. Half of the time is three single-threaded processes meeting at the one kernel lock around their pipes (197 s of contended waiting summed over tasks); on the Mac that share was a quarter.
- The emulator figures were taken before the indirect-target cache fix of [bc-translator-results.md](bc-translator-results.md) and have not been repeated since, so this does not say how much of the 84× was the emulator and how much was that fix.
- It explains the morning: the BusyBox suite had been in its first large `bc` test for six minutes when it was stopped on battery (`build/s24/busybox.rWAxqy/service-suite.partial.*`). That test is this pipeline, which takes minutes here: the suite was running, not stuck.

## 7a. Django, for the user to see (2026-11-27)

**Django 5.2.19 installs from the network, starts a project and serves its start page on the phone; the user opened it in the phone's own browser, and asked to keep it running.** `:linux` as a foreground service holding its wake lock, the B build (`b-after.apk`, `ab90712`), a fresh store. Driver `build/s24/django.sh`, evidence `build/s24/django.77cfIh/`, `django.oklZYs/` and, for the server left running from 18:30, `django.NMyuXh/` (the store was cleared once by mistake and everything was run again from a fresh store).

| Step | S24 | Mac |
| --- | ---: | ---: |
| `apk update` and `apk add python3 py3-django` (Alpine v3.24 main and community, 41 packages, 81.2 MiB) | 12.0 s (first attempt about 12 s by file times) | about 2 min |
| The same on the installed store, plus `import django` | 4.17 s | — |
| `django-admin startproject hello` in `/srv` | 2.1, 2.5 s | — |
| `manage.py runserver 127.0.0.1:8765 --noreload`, launch to the first HTTP 200 | 3.5, 4.1 s (that request 0.26 s) | — |
| Later requests (from the Mac through `adb forward`) | 0.12–0.17 s | — |

- **Open compatibility gaps, the same on both hosts as far as visible:** `manage.py migrate` applies `contenttypes.0001_initial` and then dies of a guest `SIGILL` in `auth.0001_initial`. On the Mac that is word `0x4e201bff` (`rev16 v31.16b, v31.16b` per llvm-objdump, an AdvSIMD two-register-miscellaneous instruction) and, before it, `ENOSYS` for syscall 287 (`pwritev2`). The phone shows the same `SIGILL` at the same step; whether it also hits the `ENOSYS` is not visible, since the app does not surface the kernel's ENOSYS log. The start page does not need `migrate`.
- **The first attempt lost its `apk add` result:** the request went through the headless broadcast, and Android killed the main process for a broadcast ANR at 18:12:57 while `:linux` finished the install. The driver now sends every request through main as a foreground service and stops if adb is gone for 60 s.

## 7b. The user's Astro blog (2026-11-27)

**`geminixiang/blog` (Astro 7, Svelte 5, Tailwind 4, sharp, pagefind) installs and builds on the phone, and its output matches the native build; the user checked the site through `astro preview` forwarded to the Mac.** `:linux` as a foreground service with its wake lock, the test app built from `1468486` (the complete baseline SIMD decoder, [simd-census.md](simd-census.md)) over the kept store, **a 1.5 GiB guest pool for this run only** (the default stays `MemTotal / 8`, 889 MiB here). The repository is private, so the source came from a git bundle of commit `e966274`. Driver `build/s24/blog.sh`, evidence `build/s24/blog.1YLvQ0/`.

| Step | S24 | Mac guest | Alpine VM, native |
| --- | ---: | ---: | ---: |
| `apk update && apk add nodejs npm git` | 18.7 s | 122.2 s | 5.6 s |
| `npm i -g pnpm@10.26.2` | 28.6 s | 5.0 s | 1.2 s |
| `git clone` from the bundle | 2.7 s | 1.8 s | 0.35 s |
| `pnpm install --frozen-lockfile`, downloading | 160.1 s | 49.1 s | 27.3 s |
| `pnpm build`: 42 pages, 40 optimized images, pagefind | **324.7 s** | 71.1 s | 6.5 s |
| `astro preview`, launch to the first HTTP 200 | 57.3 s | — | — |

- **Conditions.** On the charger, 35 to 39 °C during the build; the user touched the phone 230 s into the build, so its time is marked. Every step waited for two quiet minutes with the launcher in front (930 s before the first, while Settings was open); no key was sent.
- **Memory.** On the Mac the build's guest pool peaked at 1,095 MiB, and builds with 889 MiB and 1 GiB were killed by the pool's out-of-memory rule in the image step; natively the largest process alone reaches 1.37 GB resident. The phone's peak was not recorded: the app reports it only for a separate request, which the running preview blocked. The default pool is the user's decision of 2026-11-20 and was not changed.
- **Parity with the VM build:** the same 272 files; all 91 images (the 40 sharp outputs, Open Graph PNGs, SVGs) and every script and stylesheet byte-identical; 38 of the 42 HTML pages equal after masking the per-build random ids (Astro island `uid`s, a GitHub card's element ids), as the Mac guest's were. In four posts and `rss.xml` the code blocks of the first theme are not highlighted on the phone (default foreground colour, the second theme correct); the Mac guest's build matched the VM there. The likeliest cause is the highlighter giving up under the phone's slower, hotter run; not confirmed.
- **The site.** One image in the preview did not load in the browser: the blog's own `Cross-Origin-Embedder-Policy: require-corp` header in `vite preview` blocks the cross-origin `tokens.ci` image, not pi-linux (the user's reading).
- **Still `ENOSYS`, covered by fallbacks as on the Mac:** `sched_yield`, `pwritev`/`pwritev2`, `capget`, `io_uring_setup`, `statx`.
- **Afterwards:** the app was force-stopped (preview ended, wake lock released), the `adb forward` removed, the staging directory removed; the app data (1.1 GiB store with Python, Django, Node and the blog) was kept.

## 8. Not run

| Case | Why |
| --- | --- |
| The same work in each process and hosting state (`sched` phase of the driver) | written after the scheduling finding, not asked for in the afternoon |
| Clean against audited reopen for Python startup (`startup` phase) | the plain startup pairs met the budget twice |
| AAAA answers, truncation and TCP retry, mobile data, Private DNS on, a network change during a command | not reached |
| `clock_gettime` syscall counts with and without the vDSO; a Go build with the vDSO disabled | the app has no switch for either |
| A larger sample of real-worker kills | one trial per install, as on the emulator |

## 9. The 60-minute screen-off check

**Not completed: no run reached 60 minutes. In the 74 minutes that were observed, `:linux` never left foreground priority and never stopped working.** The service owns the run (the Step 3 fixture, no activity, no client, no pipe reader); main is started and then killed at minute two; every 15 s the driver samples wakefulness, both processes' `oom_score_adj` and, in the last two runs, the CPU time of `:linux`. The phone was on the charger for all of them.

| Start | Length | Samples: screen off / awake | `:linux` adj | Heartbeats (30 s apart) | Guest CPU | How it ended | Evidence in `build/s24/` |
| --- | ---: | --- | --- | --- | --- | --- | --- |
| 16:55 | 4.5 min | 2 / 16 | 200 in all 18 | 9, gaps 30.0–30.2 s | not sampled | stopped by me: the user picked the phone up 32 s in | `screenoff-in-use.UokqJc/` |
| 17:02 | 33.1 min | 113 / 13 | 200 in all 126 | 66, gaps 30.0–31.9 s | not sampled | the driver's rule of the time: awake two minutes in a row | `screenoff.xoyoAk/` |
| 17:37 | 10.7 min | 36 / 5 | 200 in all 41 | 22, gaps 30.0–30.1 s | 93% of one core | stopped by me by mistake while changing that rule to seven minutes | `screenoff-restarted.WDfgAe/` |
| 17:49 | 24.6 min | 70 / 24 | 200 in all 94 | 50, gaps 30.0–32.0 s | 93% of one core (1,378 s of 1,478 s) | charger unplugged at 18:13; the watcher stopped it, as told | `screenoff.BG7KOx/` |

- **What this does show.** With main gone (killed at minute two in the 17:02 and 17:49 runs, `KILL BACKGROUND` in the exit records; killed by the system within 17 s in the 16:55 one), `:linux` held adj 200 alone for up to 33 minutes, its heartbeats never slipped by more than 2 s, and the guest kept a core busy. Row 1 of [hosting-recommendation.md](hosting-recommendation.md) §4 asked whether `:linux` falls from 200 to 905 by itself on a long run: it did not in these.
- **What it does not show.** Sixty minutes; and a phone on battery. On the charger the phone barely suspends (6 s in 33 minutes, 6 s in 25), so nothing here says how a long command fares in deep doze, which is where the Step 3 runs lost time. The adb sampling every 15 s also keeps the link awake.
- The driver waits for five idle minutes before it would turn the screen off; it never had to, the screen was already off at each start. It sent no key.
- To finish it: `S24_SCREENOFF_AWAKE_SECONDS=420 check-s24.sh SERIAL ARCHIVE screenoff`, with the phone left alone for an hour, once on the charger and once off it.

## Scheduling of the two processes

Read from `/proc/PID/cpuset` and `oom_score_adj` while commands ran; the phone's cpusets are `top-app` 0–7, `foreground` 0–6, `background` 0–1 and 5–6 (cores 0–1 are the small ones, 7 the prime one).

| State | Main | `:linux` |
| --- | --- | --- |
| Test activity visible | could be pinned to all eight cores | bound service of the visible app: core 7 refused (`EINVAL`) |
| Foreground service, no activity | `foreground`, 0–6, adj 200 | `foreground`, 0–6, adj 200 |
| Between two commands, `:linux` not held | `background`, adj 905 | `background`, adj 905 |

| Eight-thread stress | Increments per second |
| --- | ---: |
| Native, adb shell | 3.7–3.9 M |
| App process, activity visible (30 s) | 3.5 M |
| `:linux`, behind that activity (30 s) | 0.89 M |
| `:linux`, foreground service (600 s) | 1.01 M |

- **`:linux` gets about a quarter of what the visible app process gets, in either state.** T1 shows the same direction (75.5 s in `:linux` against 32.8 s). The library and the fixtures are the same; Android schedules the two processes differently. I did not measure the app process as a foreground service without an activity, so this does not say whether the cause is the process or the missing top-app state: the `sched` phase was written for that and has not run.
- Every time in sections 5 to 7 was taken in `:linux` as a foreground service, which is what the hosting decision prescribes for a Bot command. They are the slower of the two states.

### The same cold `go build` in both hosts (U3, 2026-11-27)

Question U3 of [kernel-lock.md](kernel-lock.md#5-open-questions): are the phone's long kernel-lock holds the slower cores, or how Android schedules `:linux`? One build (`b-after.apk`, `ab90712`: narrow waiters, faults without the kernel lock, the wake lock), two stores staged the same way, the same profiled cold `go build`:

- **visible:** the app process with its activity in front (`am start`, no key sent; the user left the phone unlocked on the launcher);
- **service:** `:linux` as a foreground service, nothing shown, as in every S24 number before.

Alternating service-visible, visible-service, service-visible, 16:57–18:12 (`build/s24/u3.log`, `u3.part1.log`). Every 10 s the driver sampled each process's cpuset and `oom_score_adj` and the core each guest thread last ran on.

| S24 cold `go build` | Visible app process | `:linux` service |
| --- | ---: | ---: |
| Wall, all clean runs | 86.8, 102.4, 107.8, 90.2, 128.4, 117.0 s (median 105.1) | 160.9, 169.3, 150.2, 180.1 s (median 165.1) |
| Translated code, median | 70.4 s | 113.2 s |
| Translation | 9.5–14.3 s | 12.7–15.1 s |
| Kernel-lock wait (share of the sampled wall) | 3.6–5.2 s (3.9–4.8%) | 10.5–13.5 s (6.4–7.9%) |
| cpuset of the process during the run | `top-app` (cores 0–7) | `foreground` (0–6) about two thirds of the samples, `moderate` (0–1, 5–6) about a third |
| Cores the guest threads were seen on | 2–6 for 89% of thread samples, the prime core 7 for 6%, the small cores 0–1 for 5% | the small cores 0–1 for 59% (2.27 GHz), 5–6 for 27%, 2–4 for 14% |

- **`:linux` builds Go 1.6 times slower than the same code in the visible app process (median 165 against 105 s), and the reason is where Android runs it:** the guest threads of `:linux` spent most of the samples on the two small cores, and for a third of the samples the process was in Samsung's `moderate` cpuset, which has no core above 2.96 GHz. In the visible app process they ran on the 3.15 GHz cores and sometimes the 3.39 GHz prime core.
- It is in every part of the work, not in the lock: translated code 1.6 times slower; the lock wait is 2.7 times longer (medians 11.7 against 4.3 s) but small in both (lock holds are longer on a slower core and when a holder loses its core).
- The phone was on the charger for the first two service runs and off it for the rest (99 → 90%, 28–40 °C); the third round, the warmest, was the slowest in both arms, and the gap held in every round.
- The visible runs were marked by the driver as touched 4–5 s in: starting the activity and pressing Home at the end reset Android's activity clock, nobody touched the phone (the idle time rose without a break between the two). Each was repeated once, which is why there are six.
- **For the hosting decision:** a Bot command in `:linux` as a foreground service gets the phone's small cores; the same work shown in front gets the big ones. Whether a foreground service can ask for better cores (a performance hint, a `top-app`-class state) is not measured.

## Android killed both idle processes for memory within seconds

With the user's own apps open (`MemAvailable` about 1.5 GiB of 6.95), the phone killed the test app's cached processes between two commands: exit records `LOW_MEMORY` for main at 12:32:48 and for `:linux` at 12:32:56, in the gap between two commands of one phase, and three more in the hour after a phase had ended (`build/s24/lmk-step7.avosQi/exit-info.txt`). The next command then found a new, empty `:linux`.

- The hosting decision closes the instance after about five idle minutes. **On this phone an idle `:linux` did not last five minutes; it lasted seconds.** An instance that is open but idle, with whatever the guest left running, goes with the process. The store is built for that (kill tests, section 2 and 5), a guest process left in the background is not.
- The driver therefore keeps `:linux` a foreground service for the whole phase; with that, no further kill happened (`:linux` stayed at adj 200 while main dropped to 905 between commands).
- One request was answered `one request at a time` twice after 13:05, when a phase was continued without clearing old result files (a driver fault, fixed in the script; that evidence was not kept).
- In the afternoon the pattern held (`build/s24/busybox.m0Mtds/exit-info.txt`, 16:03–16:41): main, cached between commands, was killed for memory nine times and started again by the next command; `:linux`, held as a foreground service, lost no phase (the 100 cycles check that the worker PID never changes) and was killed twice within seconds of a phase ending and the hold being released.

## The phone now

**Clean since 18:14.** When the charger was unplugged at 18:13 the watcher stopped the screen-off run and the cleanup phase ran (`build/s24/after-cleanup-2.txt`):

- The test app `dev.geminixiang.pilinux.test` is uninstalled with its data. Step 3 had left it uninstalled, so it was not kept.
- `/data/local/tmp/pi-linux/s24` is removed. The older files in `/data/local/tmp/pi-linux` (probe, step2a, from 18–20 November) are as they were.
- No key was sent and nothing was shown on the screen in the second session; every request ran as a foreground service.

The first session ended the same way at 13:34, after adb had been away from 13:10 (`build/s24/after-cleanup.txt`).
