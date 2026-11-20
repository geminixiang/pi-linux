# Step 7 results — Mac complete, S24 deferred

**Python image reuse is deferred by decision.** The table grows and the raised limit saves 325 executable pages. On the second `python3 -c pass`, 280 of them fault with `EFAULT` before the guest loader runs; validation rejects reuse. The first missing page (`0x6fffbe9000`) is in a later executable `mmap` by the guest dynamic loader. We do not reuse arenas with unresolved pages: direct branches can enter their translated blocks without a dispatcher lookup. The S24 startup budget decides whether to revisit the cache at all.

## Python parity scope

The [six named exclusions](../tests/step7-python-ignore.txt) are applied to both sides:

| Tests | Reason |
| --- | --- |
| `test_os.PseudoterminalTests.test_open_via_ptsname`, `test_openpty`, `test_posix_pty_functions` | No terminal or PTYs by design. `test_pipe_spawnl` stays in scope; it uses a pipe. |
| `test_os.ExtendedAttributeTests.test_fds`, `test_lpath`, `test_simple` | The guest filesystem has no xattrs and returns `EOPNOTSUPP`. Revisit when a goal program or package needs them, e.g. a package using `security.capability`. |

## Scope

The S24 was unavailable. The Mac runs use the production translator and writable StoreFs. The VM reference is the pinned aarch64 Alpine image and the same Alpine 3.24.4 minirootfs as [Step 6](step6-results.md#inputs-and-rerun). Host: Apple M4, Darwin 27.0.0, 16 KiB host pages. VM: Linux `6.8.0-117-generic`, aarch64. The package repositories are live when staging; the offline comparison uses the same signed indexes and package bytes on both arms.

## Mac gates

| Check | Result |
| --- | --- |
| `apk add python3 git curl` | **Pass.** The online guest install and the offline pair exited 0; each installed 29 packages (`python3` 3.14.10-r1, `git` 2.54.1-r0, `curl` 8.23.0-r0). The offline pair has identical stdout and a 2,215-entry tree hash of `98e55c0b82f96ed861126da1a560a287118f58246628c3ec4af817019bb45a22`. |
| Python imports, thread and subprocess | **Pass.** Both print `2d711642 b'hi\n'`. The focused `/proc/self/stat` regression checks that the active sibling is counted. |
| Fixed seven-module Python suite | **Pass.** All seven modules and case outcomes match with the six named exclusions: 1,183 cases counted by each runner, 117 skipped on both, no errors or failures. |
| Git init, add, commit, log, clean status, and gc | **Pass.** Full outputs and post-gc object sets matched. Commit `72fbe4987585ccfbe3cd787085d29a557a0e29a7`, tree `16463c060c8acc0288c731e314131a8ef7f62393`, blob `2f6b6280baeba7455d452a55deed31b701c2ffd1`. |
| HTTPS clone | **Pass.** Shallow `test` branch of `octocat/Hello-World`; both had HEAD `b3cbd5bbd7e81436d2eee04537ea2b4c0cad4cdf` and the same four objects. |
| Curl HTTPS package index | **Pass.** Main aarch64 index, byte-for-byte match, SHA-256 `6a987a9931b02b53fae4171ce09d69fb5c0801cbfcf18d92b905d522b50f33a7`. |
| Offline timing | **Pass.** Final rerun: Mac **1.69 s**, VM **0.38 s**, **4.45×** by median; all five pairs meet 5×. |
| Host kill during `apk add` | **Pass.** All 1,000 counted kills recovered and passed `fsck`. Two subsequent 12-kill smoke batches also passed, including one with the final Mac binary. |
| `make check` | **Pass.** 36 Rust tests, native instruction oracle, shared-cache and guest fixtures, C ABI, Android cross-build. This is not a substitute for the package workload. |

The manifest compares names, types, permissions, uid/gid, link targets and contents. Both arms remove only the local-repository staging tree before the offline manifest. The raw offline trees differed only in `/var/log/apk.log`: the invocation timestamp is normalized, and the rest of the file is still hashed. Resolver configuration and any online indexes are separate test inputs, not part of the offline installed tree. The timed pairs exclude container startup, package download and staging. The Mac side includes CLI open and close/checkpoint. The quiet rerun started after the crash and suite jobs finished; pairs (VM/Mac, s) were `0.45/1.72`, `0.41/1.75`, `0.39/1.87`, `0.37/1.73`, `0.37/1.75`. Concurrent runs measured median ratios of 4.83× and 7.28×, including a first-batch Mac outlier of 18.17 s. The quiet result is not a guarantee under concurrent load. Final pairs were `0.37/1.71`, `0.38/1.63`, `0.38/1.69`, `0.38/1.68`, and `0.37/1.76`.

The crash driver cloned an independent staged store per trial and counted only actual host `SIGKILL` after the journal reached a random target. The three batches contributed 565, 25 and 410 kills. Two early batches hit the 10 s observation timeout and stopped; neither timeout is counted, and neither was a recovery failure. The last batch allowed up to 90 s. Counted journal lengths ranged from 7,397 to 1,809,330 bytes; `fsck` removed 133 unreferenced objects across 130 trials. The 1,000 trials used one frozen runner from early Step 7. Twelve more passed on the first closeout runner and twelve on the final binary (`build/step7/followup/final-crash-smoke/kills.jsonl`). This is process-kill recovery, not power-loss testing.

The original unfiltered Python runs used the same signed Alpine test APK and seed `20261120`. The corrected VM (`initial/native-devpts/`) passed seven modules, with 1,189 cases run (117 skipped). The guest ran 1,189 cases (126 skipped) and failed `test_os` and `test_subprocess`. An earlier non-recursive VM `/dev` bind had hidden devpts and caused three false native PTY errors. The follow-up gate keeps devpts and filters only the six named tests on both sides. It starts both roots with the same two supplementary groups so `test_chown_gid` runs on both rather than skipping in the guest. The follow-up adds the previously missing process, descriptor and transfer behavior; `sysinfo` now reports guest state rather than leaving CPython's load-average buffer uninitialized.

## Startup and lease revocation

Follow-up (after table growth): the first instrumented pair took **82.3 ms** cold and **63.1 ms** on the next start. The second start was a validation **miss**, not a warm-cache sample. Python used **37,015 slots** and **6.05 MiB of emitted code** instead of resetting on the old table limit. The 32 MiB arena reservation is unchanged. The Mac concurrency fixture grows the table with a live source block and a waiting edge, checks old and new dispatch tables, then checks the usual publication and branch-patch interleavings. Evidence: `build/step7/followup/python-cache-timing.tsv`, `python-validation.tsv`, `python-maps.strace`, and `growth-final-check.log` in the same directory.

The final Mac run, with table growth, measured a median **65.0 ms** first start and **60.8 ms** second start across nine uninstrumented C ABI pairs, plus **33.6 ms** median `pl_open`. A separate instrumented pair again showed zero image hits. The S24 budget is still untested.

Before table growth, nine uninstrumented C ABI pairs time `pl_spawn` through successful `pl_wait`, with a fresh instance for each pair and a 256 MiB guest pool. Median `pl_open` was **35.8 ms**; first `python3 -c pass` **86.9 ms**; immediate second start **84.7 ms**. Median open plus the first command was **122.1 ms**. The second start has warmed host/store state, not a warm image cache (zero hits in a separate profiled pair). This is a Mac proxy only; no S24 latency claim.

| Workload | Stops (with a runner) | Drain sum / max | Stop-to-resume sum / max |
| --- | ---: | ---: | ---: |
| Python smoke with thread and subprocess | 87 (8) | 49.0 / 17.3 μs | 397.3 / 329.0 μs |
| Git clone over HTTPS | 11 (9) | 190.5 / 28.4 μs | 232.0 / 37.8 μs |
| Git gc | 0 (0) | 0 | 0 |
| Offline apk add | 0 (0) | 0 | 0 |
| Seven-module Python run (not parity) | 706,707 (67,469) | 1.212 s / 3.75 ms | 1.938 s / 13.73 ms |

Drain measures from the stop request (including kicks and lock reacquisition) until outstanding runner leases are gone. Stop-to-resume also includes handling the operation that needed the stop. Sums cover all events and can overlap across address spaces; they are not exclusive wall-clock time. The Python suite's drain sum was under 0.7% of its 178.16 s profiled wall time, even before accounting for overlap. The goal programs do not justify the grace-period upgrade on the Mac. With the final passing suite, drain was 0.928 s total (0.87% of 107.07 s profiled wall), 0.626 ms max; stop-to-resume was 1.707 s total, 137.4 ms max. Final smoke drain was 34.7 µs total, HTTPS clone 278.9 µs, and Git gc and apk add still had no stops.

## Code and guest memory

The first table is the original measurement used for the three [decisions](decisions.md), before table growth. The final run is below it.

Per-process columns are the largest PID high-water marks, deduplicating arenas shared by threads in one process. Instance peaks count each allocated arena once, including fork-shared and idle arenas. Bytes and slots are separate event-based high-water marks; a PID can temporarily bind both old and new arenas during exec. Slots include placeholders. Full per-PID figures are in the memory JSON, with the exec image names.

| Workload | Largest PID: code MiB / slots | Instance: code MiB / slots | Live + idle arenas | Guest pool peak MiB |
| --- | ---: | ---: | ---: | ---: |
| Python start pair | 4.19 / 24,577 | 4.19 / 24,577 | 1 | 5.90 |
| Python smoke | 4.79 / 27,061 | 4.79 / 27,074 | 2 | 13.13 |
| Git init through status | 2.14 / 11,583 | 3.81 / 20,788 | 3 | 2.74 |
| Git gc | 2.02 / 10,537 | 4.31 / 23,508 | 4 | 2.97 |
| Git clone | 4.00 / 24,576 | 6.46 / 37,384 | 5 | 8.92 |
| Curl index | 4.02 / 24,577 | 4.47 / 27,052 | 2 | 6.64 |
| Offline apk add | 3.54 / 20,968 | 3.83 / 22,753 | 3 | 49.15 |
| Seven-module Python run (not parity) | 4.93 / 27,246 | 15.33 / 86,411 | 5 | 71.41 |

Each arena reserves 32 MiB of code backing with two views and about 3.50 MiB of fixed table/link metadata. Emitted bytes are not RSS. The profiler also reports host code pages touched before resets but still allocated, and the size of fixed metadata. Code backing and metadata are outside `ram_bytes`. The frame-pool peak includes page tables and cached file frames, as well as guest memory. The Python suite peaked at 17.73 MiB of touched code pages and 17.50 MiB of nominal metadata, about 35.24 MiB added as an upper estimate for those two components (not RSS, and excludes snapshots). The five arenas reserve 160 MiB of backing, mapped twice. The measurements do not call for an additional instance-wide cap for this workload, and do not size a cap for many concurrent processes. No cap was set. The highest guest pool use was **71.41 MiB**; these runs do not call for changing the 256 MiB floor or the 1/8-of-RAM rule.

Final rerun, with table growth:

| Workload | Largest PID: code MiB / slots | Instance: code MiB / slots | Live + idle arenas | Guest pool peak MiB |
| --- | ---: | ---: | ---: | ---: |
| Python start pair | 6.05 / 37,010 | 6.05 / 37,010 | 1 | 5.90 |
| Python smoke | 10.14 / 64,271 | 10.62 / 66,971 | 2 | 13.14 |
| Git init through status | 2.70 / 14,710 | 3.82 / 20,849 | 3 | 2.74 |
| Git gc | 2.93 / 15,646 | 4.34 / 23,623 | 4 | 2.97 |
| Git clone | 8.37 / 52,293 | 13.28 / 79,095 | 5 | 8.93 |
| Curl index | 7.85 / 49,243 | 8.30 / 51,717 | 2 | 6.64 |
| Offline apk add | 3.54 / 20,967 | 3.82 / 22,752 | 3 | 49.15 |
| Passing seven-module Python suite | 24.18 / 150,576 | 27.94 / 168,035 | 5 | 71.40 |

The old ~5 MiB per-process figure is not the final suite footprint: removing the fixed table limit let the suite retain substantially more code. The guest pool still peaked at **71.40 MiB**. Lease and memory policies remain as decided; rerun on the S24.

## Rerun and device work

```sh
make check
scripts/check-step7.sh "$ALPINE_ARCHIVE" 1.1.1.1
python3 scripts/step4-kill-store.py "$STAGED_STORE" "$KILL_OUT" \
  --count 1000 --max-journal 1400000 --timeout 90 \
  --apk-args '--repositories-file /step7/repositories --no-network add python3 git curl' \
  --check-package python3 --check-package git --check-package curl
```

`STAGED_STORE` is `staged/` under the evidence directory printed by the script. It is a clean install target plus the signed repository snapshot. APK fixture `python3-tests-3.14.10-r1.apk` (SHA-256 `3fd28532ea13ce603bc2253abb152e3c4e120261a31340b82e2da2c93639b41c`) is installed separately, after the clean package-tree comparison. Final evidence: `build/step7/mac-matched-groups/run.2Cue5M/` (full comparison, startup, profiles and per-PID memory). Earlier evidence: `build/step7/closeout/run.QS3x2i/` for transcripts, wall profiles, startup and per-PID memory; `build/step7/initial/native-devpts/` for the corrected VM run; `build/step7/quiet-budget/` for the five quiet timing pairs; `build/step7/initial/kill*/kills.jsonl` for the crash runs. A failing Python comparison exits nonzero; it does not prevent collecting the raw test transcript, pool peak and per-PID code measurements.

Still to do on the S24:

- Run the writable StoreFs/bootstrap and all Step 7 goal commands inside the actual `:linux` worker (not just adb). Compare the installed tree, Python smoke and seven-module suite, Git object IDs, and curl index bytes against the same VM corpus. Carry forward the [Step 6 app-network and T1 gates](step6-results.md#s24-cases-left).
- Interrupt the real worker during installs, reopen and run `fsck`; check the command status and output-spool behavior. Run **100 install/uninstall cycles**, recording retained pool frames and store objects/disk usage. This is separate from the Mac `SIGKILL` loop.
- Time `python3 -c pass` on the S24 against **1 s**, without counting an image-cache hit. Keep cold and same-instance samples separate. If it misses, design a per-file cache keyed by file identity and offset and attached at loader mappings. First read FEX-Emu's code cache and Box64's DynaCache docs and MIT source for per-library keying and validation, and cite what informed the design in [references.md](references.md). Do not start this design before measuring. Repeat the lease, code-memory and guest-frame measurements with the device configuration.
- Carry forward the [60-minute screen-off `:linux` check](decisions.md) and the [earlier device checks](step5-results.md#deferred-android-cases).
