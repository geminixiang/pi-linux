# Step 2.0 and step 3: Android hosting comparison

Measured against the pinned Alpine 3.24.4 aarch64 minirootfs (`4b14c18f…a8de`). Native reference runs the same BusyBox with its musl loader. `ls` lists the same minirootfs contents in both arms; the pipeline uses the same native BusyBox for `cat`. Comparisons are byte-for-byte on stdout and stderr and require the same exit status.

| Device | Host page size | `/proc/meminfo` MemTotal |
| --- | ---: | ---: |
| S24 | 4 KiB | 7,283,244 kB (6.95 GiB available to the OS, not a physical RAM SKU claim) |
| Android 36.1 Google APIs 16 KiB arm64 emulator | 16 KiB | 2,559,792 kB (2.44 GiB; AVD launched with `-memory 2560`) |

`make check` passed on the Mac, including the C embedding ABI test, native instruction comparisons and the fork/pipe/signal checks.

## Executable memory and correctness

| Device | Cache | In-process `arith` / `qsort` | In-process `ls` / pipeline | Service `ls` / pipeline |
| --- | --- | --- | --- | --- |
| 16 KiB emulator | RW→RX | 5/5 each | Match | Match |
| 16 KiB emulator | RW/RX aliases | 5/5 each | Match | Match |
| S24 | RW→RX | 5/5 each | Match | Match |
| S24 | RW/RX aliases | 5/5 each | Match | Match |

The emulator returned the native checksums `b9d4ffa2cfff5db1` and `bf94360aa8ff97d7`. The pipeline printed `hi\n`, with empty stderr and status 0. Neither emulator cache mode was refused.

| Device and command, seconds (min / median, n=5) | RW→RX | RW/RX aliases |
| --- | ---: | ---: |
| Emulator `arith` | 0.817 / 0.846 | 0.809 / 0.823 |
| Emulator `qsort` | 1.242 / 1.369 | 1.226 / 1.234 |
| S24 `arith` | 1.258 / 1.382 | 1.289 / 1.358 |
| S24 `qsort` | 2.117 / 2.295 | 2.177 / 2.281 |

The S24 also matched all 28 comparisons; neither cache mode was refused. There is no cache refusal errno or SELinux denial to report for these cases.

## S24 command latency

| `busybox true`, ms (min / median, n=5) | In-process | Service |
| --- | ---: | ---: |
| Cold | 21.039 / 52.555 | 110.924 / 119.894 |
| Warm | 5.969 / 7.521 | 17.782 / 18.158 |

Both start the clock on the application's main thread just before dispatch. The cold measurement starts at the activity call after app launch, not at the external `am start` command; it includes native library load, instance open, and service bind where applicable. Warm starts at the same dispatch via a headless broadcast, retaining the same process and open instance.

## S24 stdout throughput

| `busybox cat` over stdout pipe, MB/s (min / median, n=5) | In-process | Service |
| --- | ---: | ---: |
| 64 MiB read-only file | 455.92 / 512.24 | 244.40 / 255.85 |

From main-thread dispatch through EOF at the app's drain; decimal MB/s. Each run read exactly 67,108,864 bytes and exited 0. Both instances were already open.

## S24 process memory

| Hosting / process | Idle PSS / RSS (MiB) | Touching 200 MiB PSS / RSS (MiB) |
| --- | ---: | ---: |
| In-process: main | 19.4 / 95.5 | 226.9 / 305.8 |
| Service: main | 16.6 / 93.7 | 19.8 / 101.1 |
| Service: `:linux` | 17.0 / 93.8 | 223.5 / 305.5 |
| Service total minus in-process | +14.2 / +92.0 | +16.4 / +100.8 |

One idle snapshot after open; medians of three active snapshots during a foreground-service-backed run. RSS summed across processes double-counts shared pages; PSS apportions them. The package query returned only main on the S24, so `:linux` was captured separately with `dumpsys meminfo <pid>`.

## S24 fault containment

| Fault | In-process outcome | Service outcome | In-process recovery, ms (min / median) | Service recovery, ms (min / median) |
| --- | --- | --- | ---: | ---: |
| Injected Rust panic | Main survived; instance failed | Both survived; instance failed | 20.90 / 29.12 | 25.82 / 27.56 |
| Generated wild store, guard on | Main survived; instance failed | Both survived; instance failed | 21.23 / 28.97 | 22.61 / 24.30 |
| Generated wild store, guard off | Main died; no instance reply | `:linux` died; main survived and received a Binder disconnect | 41.84 / 44.14 | 112.79 / 121.75 |

Five trials per cell. The headless emulator rerun reproduced the same process and instance outcomes in all 30 trials; exit history classified the unguarded fault as a native crash, status 11. Guarded faults reported host signal 11; the fault and next command returned `PL_E_FAILED` (`-4098`). Guard-off service recovery is the **first** command after the disconnect, which starts the new service and opens an instance. Timings start at the main-thread recovery call and end at successful `true`; they exclude the external driver's polling and, for a killed client, OS app startup before that call. A successful store to the wrong but mapped address is not tested or contained by this guard.

## S24 rootfs delivery

| Variant | APK bytes | Import + store open, ms (min / median, n=5) | Import alone, ms | Local push surrogate, s |
| --- | ---: | ---: | ---: | ---: |
| Embedded archive and standalone BusyBox/musl assets | 5,600,130 | 173.78 / 270.36 | 167.67 / 258.11 | — |
| APK without assets, archive pushed | 635,499 | 155.78 / 259.31 | 150.02 / 251.68 | 1.02 / 1.16 |

Application data was cleared before each import. Both paths copy, hash and extract the same archive and open a fresh private store directory. The standalone binaries are included for APK sizing, not read separately by the step 3 importer. The push time is the local ADB transfer into app-private storage, not an internet-download estimate. The install driver was edited during this run and exited after reporting an unrelated shell error; all ten result files were independently checked for the expected variant, status and timing fields.

## Guest allocation limit

| Device | In-process: largest passing / first failing | Service: largest passing / first failing |
| --- | ---: | ---: |
| S24 | 1,021 / 1,022 MiB | 1,021 / 1,022 MiB |
| 16 KiB emulator | 1,021 / 1,022 MiB | 1,021 / 1,022 MiB |

The fixture writes to every 4 KiB guest page with the default 1 GiB pool. At 1,022 MiB the guest was terminated with guest wait status 9, distinct from a host process death. S24 host PIDs were stable within each series. The emulator's `:linux` process died between successful allocation samples and restarted in the first run, without a recorded cause. In the final run both emulator host PIDs were stable within their series; it did not reproduce the process death. No system-wide memory pressure was induced on the phone, and the test does not establish either device's limit with a larger pool.

## S24 background runs: first harness

| Hosting | Condition | Result | `oom_score_adj` over time |
| --- | --- | --- | --- |
| In-process | Normal | `done\n`, exit 0 after 29m 12s | Main 200 during the run, 905 after completion |
| In-process | Trim requests | No result by 30m; main still present | Main 200 throughout |
| Service | Normal | No result by 30m; both PIDs disappeared | Main 905 → 975, last seen at ~8m 08s; `:linux` 200 → 905 → 975, last seen at ~9m 33s |
| Service | Trim requests | No result by 30m; both PIDs disappeared | Main 905 → 975, last seen at ~4m 27s; `:linux` 200 → 905 → 925, last seen at ~25m 19s |

All four starts were headless with the phone already dozing. Every sample reported `Dozing`; the harness did not change screen or power settings. Times for last-seen samples are relative to the first sample, at roughly 17 s intervals.

Each case used five short calibrations to pick an iteration count for a nominal ten-minute run. That calibration did not predict wall time under sustained load: the one observed completion took 29m 12s. An in-process timeout with the host still present does not show that the guest stopped. Lost service-hosted results do not establish whether the command finished, whether LMK acted, or why either PID disappeared. In this harness main owns the read ends and writes the result file, so the service alone cannot report completion if main is gone.

Only app-targeted `am send-trim-memory … RUNNING_CRITICAL` was used. The first timed request produced no error, but repetitions were rejected (`Unable to set a higher trim level than current level` or `Unknown process`). This is a test with trim requests, not proof of survival under system-wide memory pressure. The test app was uninstalled after the last case.

## S24 background runs: host-owned recheck

All four normal, screen-off trials finished with guest exit status 0. In the second service trial Android killed cached main for low memory, and `:linux` kept running and wrote the result.

The foreground service launched the same single-task fixture directly in its host, with no activity, Binder client, or pipe reader needed for completion. Each run had a 30-minute observation window. No trim requests were sent. The fixed workload was 450 billion loop iterations, estimated at 179 s of CPU from a short run of the same fixture on the S24. There was no new screen-on calibration; actual guest CPU varied from 154 to 282 s. Every sampled power state was `Dozing`, and all in-app samples were non-interactive.

| Trial | Guest result | Wall (s) | Guest CPU (s) | Wall / CPU | Heartbeat gaps (s) |
| --- | --- | ---: | ---: | ---: | --- |
| In-process 1 | Done, status 0 | 514.1 | 281.7 | 1.82× | 15 gaps; typically 30.0; long gaps 38.1, 42.3, 44.2, 47.1 |
| Service 1 | Done, status 0 | 155.1 | 153.8 | 1.01× | 5 gaps, 30.00–30.01 |
| In-process 2 | Done, status 0 | 169.7 | 168.5 | 1.01× | 5 gaps, 30.00–30.01 |
| Service 2 | Done, status 0 | 370.2 | 246.2 | 1.50× | 11 gaps, 30.00–32.65 |

Wall uses `elapsedRealtimeNanos`; CPU uses `CLOCK_THREAD_CPUTIME_ID` on the guest worker. Heartbeats append wall time, uptime, and guest CPU accounting ticks roughly every 30 s. Compared with uptime, wall included 51.6 s of suspend in in-process trial 1 and 9.8 s in service trial 2, versus effectively none in the other trials. Suspend accounts for only part of the wall/CPU gap. The heartbeat and CPU clocks do not identify the cause of the remaining delay or measure CPU frequency.

| Trial | Main PID and exit record | `:linux` PID and exit record |
| --- | --- | --- |
| In-process 1 | 6138, alive; no exit record | Not started |
| Service 1 | 11791, alive; no exit record | 11813, alive; no exit record |
| In-process 2 | 13325, alive; no exit record | Not started |
| Service 2 | 15269, `LOW_MEMORY` (3), status 0, importance 400, description `null`; 2026-11-20 05:27:37.898 device time (UTC+08:00) | 15289, alive; no exit record |

Exit records are from `dumpsys activity exit-info` taken after each run and before the driver's next force-stop or uninstall. In service trial 2, main's recorded death preceded the host's result by about 24 s. The exit record establishes why main died in this trial, not why PIDs disappeared in the first harness or what happens under induced pressure. The test app was uninstalled after the last trial.

## Trade-off

- **Correctness:** both cache modes and both hosting arrangements matched the native reference on both devices.
- **Latency:** service median was 67.3 ms higher cold and 10.6 ms higher warm. This measures the whole dispatch, including scheduling, not isolated Binder overhead.
- **Throughput:** service median was about half the in-process median with the same file and pipe reader. This is not an isolated measure of pipe or Binder bandwidth.
- **Memory:** the second hosting process added 14.2 MiB total PSS idle and 16.4 MiB while the guest touched 200 MiB.
- **Containment:** panic and guarded wild store failed the instance without killing its host. Unguarded generated fault killed the library host; only separate-process hosting kept main alive.
- **Background:** both hostings finished twice with a fixed workload and host-owned reporting. One service trial finished after Android killed cached main for low memory. Timing varied between repeats in both hostings; the sample does not isolate a hosting effect or establish survival under induced pressure.
- **Rootfs:** embedded assets added 4,964,631 bytes. Median import and open times differed by 11 ms before transport. This is HostFs import, not the step 4 journal-backed install.
- **Allocation:** the guest pool boundary was the same in both hostings on both devices. That does not establish the system LMK threshold or the device's physical maximum.

## Reproduce

```sh
make check
scripts/check-step3-emulator.sh "$ALPINE_ARCHIVE" all
```

The emulator harness cleans test data before installing the fixture, verifies the host page size, and shuts down on exit. The first boot reused package data; the harness detected the existing rootfs and stopped before measuring. That attempt is excluded.

For the headless background recheck, run `scripts/recheck-step3-background.sh "$S24_SERIAL" "$OUT" prepare`, then `scripts/recheck-step3-background.sh "$S24_SERIAL" "$OUT" run 450000` with the phone screen off.

Local raw evidence: S24 `build/step3-s24-solo/run.seN0UE/`; background recheck `build/step3-background-recheck/run.67f7fg/`; final emulator `build/step3-16k-solo/run.AkEh6H/`, first emulator allocation check `build/step3-16k-solo/run.qgMRCC/`. The S24 drivers require an explicit serial and an exclusively available phone; only the `latency` phase's cold calls start an activity.
