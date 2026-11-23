# The deferred S24 cases

**Stopped at 13:10 on 2026-11-23, unfinished and with the phone not cleaned up.** The phone left its Wi-Fi during Step 8 and wireless adb has been offline since (one short reconnect at 13:19). Still on the phone: the test app `dev.geminixiang.pilinux.test` with over 1 GiB of data and its `:linux` foreground service (idle), and about 110 MiB in `/data/local/tmp/pi-linux/s24`. See [The phone now](#the-phone-now).

**Everything that ran passed**, in the app process and in `:linux` where both were asked for:

- **Step 1.** T1 with crypto, LSE and SIMD; guest `AT_HWCAP` equals the tested mask; SHA3, SM4 and SVE raise guest `SIGILL`. `CNTFRQ_EL0`/`CNTVCT_EL0` pass on every core, so **the vDSO is now advertised on Android** and its fixtures pass.
- **Step 4.** Bootstrap and manifest, `apk`, 1,000 × `busybox true` at 0.85× native, kill of the real worker.
- **Step 5.** Dual view, `B` patch stress, publication; thread fixture; 30 s stress with the pool audit.
- **Step 6.** DNS, socket options, netlink, `wget`, `apk update`, `apk add curl`, `curl` over HTTPS, 100 MiB hash, EVP at 0.93–1.79× native.
- **Step 7.** Install tree, Python smoke, Git ids, clone, curl index, kill during install. **`python3 -c pass` takes 250 ms cold and 228 ms on the second start, against the 1 s budget.**
- **Step 8.** `node -e` 0.8 s, `npm install` 15.8 s, `npm test` 10.7 s, `go version` 0.2 s, `cargo build` 6.9 s, and the three toolchain installs.

**Not run** (section 8): the BusyBox suite to the end, the ten-minute stress, the seven-module Python suite, the 100 cycles, `go build`, `go test`, `cargo test`, `gh`/`rg`/`uv`/`jq`, the `bc` pipeline with a native arm, and the 60-minute screen-off check.

**Two findings about hosting that were not on the list:**

- With the user's apps open, Android killed both idle test processes for memory **within seconds** of a command, not after minutes ([below](#android-killed-both-idle-processes-for-memory-within-seconds)).
- With an activity visible, `:linux` ran the same eight-thread work at **a quarter** of the app process's rate ([Scheduling](#scheduling-of-the-two-processes)).

No failure needed a design change.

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
- **How a command is hosted.** A phase asks for a visible activity. The driver gives it one only while the phone is awake, unlocked and showing the launcher; otherwise the main process runs the request as a foreground service (`LocalForeground`) and binds `:linux` from there. The first phases (oracles, capabilities, kill, 30 s stress, network) ran behind a visible activity. From Step 7 on the user had another app open, so everything ran as a foreground service. The two states schedule differently, see [Scheduling](#scheduling-of-the-two-processes).
- **Power.** The brief said the phone was on the charger. It was not until 12:24 (34% falling to 25%), and it was unplugged again at 13:08 at 82%, so the last Step 8 cases (`go version` to `cargo build`) ran on battery. Until then the long runs were held back and a 20% floor was enforced; the order of the short cases follows the brief, the long runs came after power arrived.
- **The phone.** No setting was changed, no other package was touched, no sound was played. Cleanup did not happen, see [The phone now](#the-phone-now).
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
| 1,000 × `busybox true` in one shell, `:linux`, against the same loop natively (adb shell, pinned BusyBox and musl loader) | **Pass, 0.85× native by medians** (5.07 s guest, 5.98 s native; five pairs, all exit 0). Pairs, native/guest s: 6.07/5.36, 5.98/4.66, 6.05/5.26, 2.17/2.47, 5.71/5.07 | — | 0.19 / 0.588 s, 3.10× | `busybox.rWAxqy/{native,service}-true-*` |
| Kill of the real worker during the offline Step 4 install | **Pass.** `SIGKILL` (exit record: `SIGNALED`, status 9) 271,600 journal bytes into the install; main lived, kept the partial output (184 bytes) and reported `service disconnected` with no wait status; `fsck`: 0 tail bytes, 200 garbage objects removed, 0 torn, 0 missing; a new worker opened in 42 ms and ran `apk info` | 1,000 kills | one trial | `kill.F8R06q/kill-step4*` |
| BusyBox upstream suite, failure parity | **Not completed.** 135 result lines, all `PASS`, up to `bc ibase`; stopped in the first large `bc` test (section 7) | 13 failures on both sides | 13, in 1,152 s | `busybox.rWAxqy/service-suite.partial.stdout` |

- **`busybox true` is slow natively on this phone, not fast in the guest.** A native `fork` and `exec` of the pinned binary costs 6 ms here (4.9 s of the 6.0 s is system time) against 0.19 ms on the emulator and 2.0–3.4 ms in the Step 2b runs on this same phone. The guest pays 5 ms per run; on the emulator it paid 0.6 ms. The fourth pair shows both arms 2.5 times faster for a moment, so the phone's own state (it was discharging at 30% and in use) moves the numbers more than the translator does. The 5× budget is met with a wide margin; the absolute 5 ms is the number to keep for short commands.
- The kill script needed one change for current main: `pl_close` now seals a short journal instead of emptying it, so the script counts 1,000 bytes from the sealed length (`d46f799`).

## 3. Step 5

| Case | S24 result | Mac | 16 KiB emulator | Evidence in `build/s24/` |
| --- | --- | --- | --- | --- |
| Dual view, `B` patch stress, publication | **Pass in both processes** (section 1) | pass | pass | `oracles.rEfDgq/{in,service}-shared.stdout` |
| Contention, TLS and futex fixture against native | **Pass in both processes:** output and exit equal to the native run on the phone | pass | pass | `stress.MwzLNX/*-threads.stdout` |
| Eight-thread stress, 30 s, both processes, with the pool audit | **Pass in both.** Each run checks its own atomic count and copy-on-write contents; the audit found every reference consistent and two frames left (root and vvar) | — | pass at 30 s | `stress.MwzLNX/` |
| Eight-thread stress, 10 minutes, `:linux`, with the pool audit | **Not run** (section 8) | pass, 600 s | not run | — |

30 s run, activity visible:

| Arm | Atomic increments / map rounds / fork pairs | Profile wall | Contended kernel-lock sum | Lease drain / stop-to-resume sums | Stops | Guest pool peak |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Native (adb shell) | 111,854,080 / 436,930 / 13,660 | 30.63 s (56.5 s system) | — | — | — | — |
| App process | 105,000,960 / 410,160 / 12,821 | 31.69 s | 5.76 s | 14.92 / 17.08 s | 455,935 | 392 KiB |
| `:linux` | 26,576,128 / 103,813 / 3,248 | 33.28 s | 6.33 s | 16.45 / 18.27 s | 116,094 | 328 KiB |

- **In the app process the guest does 94% of the native work.** Native spends its time in the phone's kernel (`mmap`, `fork`: 56.5 s of system time over eight threads); the guest does those in its own kernel. On the emulator the same guest did a quarter of native.
- **`:linux` did a quarter of the app process in the same phase.** It is the same library and the same fixture; the difference is where Android lets each process run ([Scheduling](#scheduling-of-the-two-processes)). The sums overlap across threads and are not wall time.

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
| Seven-module Python suite | **Not run** (section 8) | 1,183 tests, 117 skips, same outcomes | same, 321 s |
| Git init, add, commit, log, status; gc | **Pass:** commit `72fbe498…29a7`, tree `16463c06…2393`, blob and post-gc object set equal to the VM; 0.49 s and 0.57 s | same ids | same ids |
| HTTPS shallow clone | **Pass:** HEAD `b3cbd5bb…4cdf` and the same four objects, 1.91 s | same | same, 1.60 s |
| Curl package index over HTTPS | **Pass:** bytes equal to the VM's main index fetched the same hour (`ef12e143…001e`), 1.36 s | byte equal | byte equal, 1.12 s |
| Kill of the real worker during the Step 7 install | **Pass.** `SIGKILL` 11,265 journal bytes into the install; main kept the partial output and reported the disconnect; `fsck`: 0 tail, 1 garbage object, 0 torn, 0 missing; reopen in 66 ms (`kill.F8R06q/kill-step7*`) | 1,000 kills | one trial |
| 100 install/uninstall cycles | **Not run** (section 8) | — | flat after cycle 1: 122 objects |

### `python3 -c pass` against the 1 s budget

**Met with a wide margin: 250 ms cold, 228 ms on the second start (medians of five).** Fresh instance for each pair, no image-cache hit in either start (the profiled pair counts zero hits and one validation miss, as on the Mac), timed around JNI spawn and wait.

| | Open | First `python3 -c pass` | Second, same instance |
| --- | ---: | ---: | ---: |
| S24, five pairs | 42.6–67.0 ms, median 52.9 | 221.7–308.5 ms, **median 249.6** | 176.1–272.0 ms, **median 227.8** |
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

The code and pool figures are within 1% of the Mac's and the emulator's for the same workloads, as they should be: they count guest pages and emitted bytes, not time. The 256 MiB floor and the 1/8 rule stand for Step 7.

## 6. Step 8, the user's tools

`:linux` as a foreground service, one store holding all three toolchains, installed offline from the signed snapshot of [step8-results.md](step8-results.md) (the same package bytes as the Mac and the VM), pool 889 MiB. Each timed command opens the instance, runs and closes it; the times below are spawn to exit, the open is separate (47–180 ms with this store). Evidence: `build/s24/step8.7d8rGo/` (Node and the Go install) and `build/s24/step8.1SDAEA/` (the rest). **The run was cut after `cargo build`: the phone left its Wi-Fi at about 13:10 and adb went with it.**

| Check | S24 result | S24 time | Mac guest (latest in its page) | VM native |
| --- | --- | ---: | ---: | ---: |
| `apk add nodejs npm` | pass | 3.15 s | 2.18 s | 0.42 s |
| `node -e` | pass, prints `6` | 0.80 s (0.79–0.89, three runs) | 0.24 s | 0.03–0.05 s |
| V8 optimize/deoptimize | pass, `optimize, deoptimize, optimize: 42` | 1.19 s (1.17–1.23) | 0.51 s | 0.03 s |
| `npm install` | pass, `added 3 packages in 13s` | 15.8 s (one profiled run) | 2.96 s | 0.36 s |
| `npm test` (staged dependencies) | pass | 10.65 s (10.2–11.1) | 4.7 s | 0.17–0.19 s |
| `apk add go` | pass | 10.96 s | 6.18 s | 1.30 s |
| `go version` | pass, `go1.26.11 linux/arm64` | 0.20 s | 0.10 s with open and close | 0.007 s |
| `apk add rust cargo` | pass | 7.26 s | 5.60 s | 1.78 s |
| `rustc --version`, `cargo --version` | pass, 1.96.1 | 0.62 s | 0.26 s | 0.03 s |
| `cargo new` | pass | 0.40 s (profiled) | 0.18 s | 0.01 s |
| `cargo build` and run | pass, prints `rust: 42` | 6.86 s (one profiled run) | 1.55–2.2 s | 0.18 s |
| `cargo test`; `go build`, `go test`; `gh`, `rg`, `uv`, `jq` | **not run** | — | | |

- **Nothing here could be timed natively on the phone.** Node, Go and Rust are Alpine packages with a musl loader path Android does not have. The four static binaries can run from the adb shell and are staged there for a native arm; the run stopped before them.
- **Everything that ran passes, at 1.3 to 5 times the Mac guest's time** (the installs at the low end, `npm install` at the high end). The S24's cores are slower than an M4, and `:linux` as a foreground service is kept off the prime core (below). For a Bot these are usable times except `npm install` (16 s for three packages) and `npm test` (11 s).
- `npm install` includes the registry; the phone's link was slow that hour (section 4), so part of the 15.8 s is network. The profile attributes 7.2 s to translated code and 3.8 s to translation of 16.6 s sampled.

Profiled runs (one each):

| Workload | Largest PID code MiB | Instance code MiB | Guest pool peak MiB | Whole-arena flushes | Invalidations by page (pages / blocks) | Stops / drain sum |
| --- | ---: | ---: | ---: | --- | --- | ---: |
| `apk add nodejs npm` | 3.69 | 6.86 | 50.3 | 0 | 0 | 1 / 0 |
| `node -e` | 22.47 | 22.94 | 29.8 | 0 | 7 / 323 | 3,243 / 4.6 ms |
| V8 optimize/deoptimize | 31.99 | 32.45 | 34.9 | 1, arena full | 14 / 299 | 3,254 / 5.3 ms |
| `npm install` | 31.99 | 32.49 | 73.3 | 8, arena full | 241 / 6,228 | 8,751 / 0.39 s |
| `npm test` | 31.99 | 70.20 | 71.0 | 4: 2 arena full, 2 shared after fork | 188 / 7,638 | 15,395 / 0.38 s |
| `apk add go` | 3.55 | 3.85 | 50.2 | 0 | 0 | 0 |
| `go version` | 4.23 | 4.70 | 8.4 | — | — | 13 / 1.1 ms |
| `apk add rust cargo` | 3.54 | 3.84 | 50.1 | 0 | 0 | 0 |
| Rust and Cargo versions | 17.84 | 21.54 | 40.1 | — | — | 5 / 0.2 ms |
| `cargo new` | 7.16 | 7.92 | 13.0 | — | — | 4 / 0 |

- **The 32 MiB arena fills on the phone as on the Mac** (decision U3 waited for this): `npm install` took 8 whole flushes for a full arena (9 on the Mac) and none for a write to code; page invalidation works the same (241 calls, 6,228 blocks). The pool peaks match the Mac's (73 against 65 MiB for `npm install`).
- The pool question for Go (does the build fit in 889 MiB on the phone, where the Mac needed 331–395 MiB) is **not answered**: `go build` did not run.
- The driver's case list treated `npm-install` as an install (`*-install`), so it has one profiled run and no quiet ones. Not fixed before the phone left.

## 7. The `bc` pipeline: emulator or real?

**Not measured as its own case; one observation.** The full BusyBox suite was started in `:linux` at 12:02:45 on battery. After `PASS: bc ibase` it entered the first large `bc | bc | md5sum` test and had used 10 min 05 s of CPU at 2–3 cores without finishing when it was stopped at about 12:09 to save the battery (`build/s24/busybox.rWAxqy/service-suite.partial.*`). No native time for the same pipeline was taken on the phone, so there is no ratio. What it does say: the pipeline is slow on the real phone too, not only in the emulator; minutes, where the Mac guest needs seconds.

## 8. Not run

| Case | Why | To run it |
| --- | --- | --- |
| BusyBox suite failure parity (Step 4) | stopped after 6 minutes to save battery, then the phone left | `check-s24.sh SERIAL ARCHIVE busybox` |
| Ten-minute eight-thread stress in `:linux` (Step 5) | held back while on battery, then the phone left | `DEVICE_STRESS_HOSTS=service check-s24.sh … stress` |
| Seven-module Python suite, 100 install/uninstall cycles (Step 7) | same | `check-s24.sh … step7` (without `DEVICE_SKIP_PYTHON_SUITE`), `… cycles` |
| `cargo test`, `go build`, `go test`, `gh`, `rg`, `uv`, `jq` (Step 8) | adb lost at 13:10 | `check-s24.sh … step8` (12 minutes of staging over this link) |
| `bc` pipeline with a native arm | the user said not to start it | `check-s24.sh … bc` |
| 60-minute screen-off `:linux` check | the user said not to start it | `check-s24.sh … screenoff` (written, never run) |
| The same work in each hosting state (`sched` phase) | written after the finding below, never run | `check-s24.sh … sched` |
| Clean against audited reopen for Python startup; AAAA, TCP retry, mobile data, Private DNS, network change | not reached | — |

## Scheduling of the two processes

Read from `/proc/PID/cpuset` and `oom_score_adj` while commands ran; the phone's cpusets are `top-app` 0–7, `foreground` 0–6, `background` 0–1 and 5–6 (cores 0–1 are the small ones, 7 the prime one).

| State | Main | `:linux` |
| --- | --- | --- |
| Test activity visible | could be pinned to all eight cores | bound service of the visible app: core 7 refused (`EINVAL`) |
| Foreground service, no activity | `foreground`, 0–6, adj 200 | `foreground`, 0–6, adj 200 |
| Between two commands | `background`, adj 905 | `background`, adj 905 |

- **With an activity visible, `:linux` got a quarter of the app process's throughput** on the same eight-thread fixture (26.6 M against 105.0 M increments in 30 s) and took 2.3 times as long for T1 (75.5 s against 32.8 s). The two processes are scheduled differently by Android; the library is the same. This is two measurements, not a controlled comparison: the `sched` phase was written for that and has not run.
- All of sections 5 and 6 ran in the foreground-service state, which is what the hosting decision prescribes for a Bot command.

## Android killed both idle processes for memory within seconds

With the user's own apps open (`MemAvailable` about 1.5 GiB of 6.95), the phone killed the test app's cached processes between two commands: exit records `LOW_MEMORY` for main at 12:32:48 and for `:linux` at 12:32:56, in the gap between two commands of one phase, and three more in the hour after a phase had ended (`build/s24/lmk-step7.avosQi/exit-info.txt`). The next command then found a new, empty `:linux`.

- The hosting decision closes the instance after about five idle minutes. **On this phone an idle `:linux` did not last five minutes; it lasted seconds.** An instance that is open but idle, with whatever the guest left running, goes with the process. The store is built for that (kill tests, section 2 and 5), a guest process left in the background is not.
- The driver therefore keeps `:linux` a foreground service for the whole phase; with that, no further kill happened (`:linux` stayed at adj 200 while main dropped to 905 between commands).
- One request was answered `one request at a time` twice after 13:05, when a phase was continued without clearing old result files (a driver fault, fixed in the script; that evidence was not kept).

## The phone now

adb dropped between 13:09:33 and 13:10:33 (`build/s24/battery-watch.log`), when the phone left its Wi-Fi; the port scan finds a port but the device stays `offline`. Left behind, all of it mine:

| What | Where | How to remove |
| --- | --- | --- |
| The test app, over 1 GiB of data (a store with Node, Go and Rust), and its `:linux` foreground service, idle unless `cargo build` was still finishing | package `dev.geminixiang.pilinux.test` ("pi-linux test") | uninstall the app on the phone, or `adb uninstall dev.geminixiang.pilinux.test`. Step 3 had left it uninstalled, so it should go |
| BusyBox, the musl loader, the EVP fixture and `libcrypto`, two stress fixtures, four static binaries (about 110 MiB) | `/data/local/tmp/pi-linux/s24` | `adb shell rm -rf /data/local/tmp/pi-linux/s24` |

With adb back, `scripts/check-s24.sh SERIAL ARCHIVE cleanup` does both. The older files in `/data/local/tmp/pi-linux` (probe, step2a, from 18–20 November) were not touched. The last thing shown on the phone by this session was a test activity over the launcher at 13:06; it closes itself when its command ends.
