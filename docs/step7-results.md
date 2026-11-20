# Step 7 results — Mac / aarch64 Alpine VM

**Python parity design blocker: extended attributes.** The [follow-up decision](decisions.md) pulls the listed Linux behavior forward and allows only PTY exclusions. The stock VM passes `test.test_os.ExtendedAttributeTests.test_fds`, `.test_lpath`, and `.test_simple`; pi-linux skips all three. `Fs` exposes no xattr operations, and StoreFs has no xattr state in its inode, journal or snapshot formats. A transient or host-backed stub would not implement writable guest filesystem semantics. Decide the scope and persistence of guest xattrs (including which namespaces and backends to support) before landing that design. No additional exclusions were made. `copy_file_range`, `splice`, and `/proc/self/status` also cause native-pass/guest-skip differences and are not exclusions.

The only planned parity exclusions are `test.test_os.PseudoterminalTests.test_open_via_ptsname`, `.test_openpty`, and `.test_posix_pty_functions` (no terminal by design). `test_pipe_spawnl` stays in scope: it uses a pipe, not a PTY.

**Python image-cache design blocker: the saved code includes DSOs that are not mapped at `pl_spawn`.** The table now grows and the raised limit saves 325 executable pages. On the second `python3 -c pass`, 280 of them fault with `EFAULT` before the guest loader runs; the original byte validation correctly rejects reuse. The first missing page (`0x6fffbe9000`) is in a later executable `mmap` from the guest dynamic loader. A larger limit alone cannot give a safe hit. Decide whether to defer arena activation until the guest mappings exist, or keep only a separately validated loader-prefix cache. Do not accept unresolved pages in a reusable arena: direct branches can enter their translated blocks without a dispatcher lookup.

## Scope

The S24 was unavailable. The Mac runs use the production translator and writable StoreFs. The VM reference is the pinned aarch64 Alpine image and the same Alpine 3.24.4 minirootfs as [Step 6](step6-results.md#inputs-and-rerun). Host: Apple M4, Darwin 27.0.0, 16 KiB host pages. VM: Linux `6.8.0-117-generic`, aarch64. The package repositories are live when staging; the offline comparison uses the same signed indexes and package bytes on both arms.

## Mac gates

| Check | Result |
| --- | --- |
| `apk add python3 git curl` | **Pass.** The online guest install and the offline pair exited 0; each installed 29 packages (`python3` 3.14.10-r1, `git` 2.54.1-r0, `curl` 8.23.0-r0). The offline pair has identical stdout and a 2,215-entry tree hash of `98e55c0b82f96ed861126da1a560a287118f58246628c3ec4af817019bb45a22`. |
| Python imports, thread and subprocess | **Pass.** Both print `2d711642 b'hi\n'`. The focused `/proc/self/stat` regression checks that the active sibling is counted. |
| Fixed seven-module Python suite | **Parity not met.** The VM with working devpts passes all seven. The Mac passes `test_grammar`, `test_long`, `test_float`, `test_struct`, and `test_threading`. `test_os` has 17 errors; `test_subprocess` has 18 errors and 4 failures. |
| Git init, add, commit, log, clean status, and gc | **Pass.** Full outputs and post-gc object sets matched. Commit `72fbe4987585ccfbe3cd787085d29a557a0e29a7`, tree `16463c060c8acc0288c731e314131a8ef7f62393`, blob `2f6b6280baeba7455d452a55deed31b701c2ffd1`. |
| HTTPS clone | **Pass.** Shallow `test` branch of `octocat/Hello-World`; both had HEAD `b3cbd5bbd7e81436d2eee04537ea2b4c0cad4cdf` and the same four objects. |
| Curl HTTPS package index | **Pass.** Main aarch64 index, byte-for-byte match, SHA-256 `6a987a9931b02b53fae4171ce09d69fb5c0801cbfcf18d92b905d522b50f33a7`. |
| Offline timing | **Pass in the quiet rerun.** Mac median **1.75 s**, VM **0.39 s**, **4.49×**. All five quiet pairs were within 5×. A concurrent run missed the budget. |
| Host kill during `apk add` | **Pass for the 1,000 counted kills.** Every reopen and `fsck` succeeded; no missing or torn objects. Twelve extra kills passed with the closeout binary. |
| `make check` | **Pass.** 34 Rust tests, native instruction oracle, shared-cache and guest fixtures, C ABI, Android cross-build. This is not a substitute for the package workload. |

The manifest compares names, types, permissions, uid/gid, link targets and contents. Both arms remove only the local-repository staging tree before the offline manifest. The raw offline trees differed only in `/var/log/apk.log`: the invocation timestamp is normalized, and the rest of the file is still hashed. Resolver configuration and any online indexes are separate test inputs, not part of the offline installed tree. The timed pairs exclude container startup, package download and staging. The Mac side includes CLI open and close/checkpoint. The quiet rerun started after the crash and suite jobs finished; pairs (VM/Mac, s) were `0.45/1.72`, `0.41/1.75`, `0.39/1.87`, `0.37/1.73`, `0.37/1.75`. Concurrent runs measured median ratios of 4.83× and 7.28×, including a first-batch Mac outlier of 18.17 s. The quiet result is not a guarantee under concurrent load.

The crash driver cloned an independent staged store per trial and counted only actual host `SIGKILL` after the journal reached a random target. The three batches contributed 565, 25 and 410 kills. Two early batches hit the 10 s observation timeout and stopped; neither timeout is counted, and neither was a recovery failure. The last batch allowed up to 90 s. Counted journal lengths ranged from 7,397 to 1,809,330 bytes; `fsck` removed 133 unreferenced objects across 130 trials. The 1,000 trials used one frozen runner from early Step 7; 12 more passed on the closeout runner. This is process-kill recovery, not power-loss testing.

The Python runs use the same signed Alpine test APK, seed `20261120`, and seven modules with no subtest exclusions. The VM ran 1,189 cases (117 skipped); the guest ran 1,189 (126 skipped). The earlier non-recursive VM `/dev` mount hid devpts and made three PTY cases fail natively with `ENOENT`; the separate `initial/native-devpts/` run fixed the mount and passed all seven. The stock guest still has no PTY by design. Other remaining differences include credentials, priority/affinity, open flags/FIFO walking, and descriptor and sendfile behavior. The synthetic kernel does not implement `sysinfo(2)` yet; some of CPython's printed load averages are invalid and were not used as timing data.

## Startup and lease revocation

Follow-up (after table growth): the first instrumented pair took **82.3 ms** cold and **63.1 ms** on the next start. The second start was a validation **miss**, not a warm-cache sample. Python used **37,015 slots** and **6.05 MiB of emitted code** instead of resetting on the old table limit. The 32 MiB arena reservation is unchanged. The Mac concurrency fixture grows the table with a live source block and a waiting edge, checks old and new dispatch tables, then checks the usual publication and branch-patch interleavings. Evidence: `build/step7/followup/python-cache-timing.tsv`, `python-validation.tsv`, `python-maps.strace`, and `growth-final-check.log` in the same directory.

Before table growth, nine uninstrumented C ABI pairs time `pl_spawn` through successful `pl_wait`, with a fresh instance for each pair and a 256 MiB guest pool. Median `pl_open` was **35.8 ms**; first `python3 -c pass` **86.9 ms**; immediate second start **84.7 ms**. Median open plus the first command was **122.1 ms**. The second start has warmed host/store state, not a warm image cache (zero hits in a separate profiled pair). This is a Mac proxy only; no S24 latency claim.

| Workload | Stops (with a runner) | Drain sum / max | Stop-to-resume sum / max |
| --- | ---: | ---: | ---: |
| Python smoke with thread and subprocess | 87 (8) | 49.0 / 17.3 μs | 397.3 / 329.0 μs |
| Git clone over HTTPS | 11 (9) | 190.5 / 28.4 μs | 232.0 / 37.8 μs |
| Git gc | 0 (0) | 0 | 0 |
| Offline apk add | 0 (0) | 0 | 0 |
| Seven-module Python run (not parity) | 706,707 (67,469) | 1.212 s / 3.75 ms | 1.938 s / 13.73 ms |

Drain measures from the stop request (including kicks and lock reacquisition) until outstanding runner leases are gone. Stop-to-resume also includes handling the operation that needed the stop. Sums cover all events and can overlap across address spaces; they are not exclusive wall-clock time. The Python suite's drain sum was under 0.7% of its 178.16 s profiled wall time, even before accounting for overlap. The goal programs do not justify the grace-period upgrade on the Mac.

## Code and guest memory

These are the original measurements used for the three [decisions](decisions.md), before the follow-up table growth. The follow-up startup sample is above; the full suite measurements have not been repeated with the larger table.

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

## Rerun and device work

```sh
make check
scripts/check-step7.sh "$ALPINE_ARCHIVE" 1.1.1.1
python3 scripts/step4-kill-store.py "$STAGED_STORE" "$KILL_OUT" \
  --count 1000 --max-journal 1400000 --timeout 90 \
  --apk-args '--repositories-file /step7/repositories --no-network add python3 git curl' \
  --check-package python3 --check-package git --check-package curl
```

`STAGED_STORE` is `staged/` under the evidence directory printed by the script. It is a clean install target plus the signed repository snapshot. APK fixture `python3-tests-3.14.10-r1.apk` (SHA-256 `3fd28532ea13ce603bc2253abb152e3c4e120261a31340b82e2da2c93639b41c`) is installed separately, after the clean package-tree comparison. Evidence: `build/step7/closeout/run.QS3x2i/` for transcripts, wall profiles, startup and per-PID memory; `build/step7/initial/native-devpts/` for the corrected VM run; `build/step7/quiet-budget/` for the five quiet timing pairs; `build/step7/initial/kill*/kills.jsonl` for the crash runs. A failing Python comparison exits nonzero; it does not prevent collecting the raw test transcript, pool peak and per-PID code measurements.

Still to do on the S24:

- Run the writable StoreFs/bootstrap and all Step 7 goal commands inside the actual `:linux` worker (not just adb). Compare the installed tree, Python smoke and seven-module suite, Git object IDs, and curl index bytes against the same VM corpus. Carry forward the [Step 6 app-network and T1 gates](step6-results.md#s24-cases-left).
- Interrupt the real worker during installs, reopen and run `fsck`; check the command status and output-spool behavior. Run **100 install/uninstall cycles**, recording retained pool frames and store objects/disk usage. This is separate from the Mac `SIGKILL` loop.
- Time cold `python3 -c pass` and same-instance starts against **1 s**. Verify a reuse hit before calling a sample image-cache warm. Repeat the lease, code-memory and guest-frame measurements with the device configuration. Android cross-builds do not answer these questions.
- Carry forward the [60-minute screen-off `:linux` check](decisions.md) and the [earlier device checks](step5-results.md#deferred-android-cases).
