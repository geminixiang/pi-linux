# Step 8 — Mac development-tool probe

**`npm install`, `go build` and `go test` now match the VM on the Mac.** Go was verified with an 889 MiB pool; that is not the small-phone result. A vector `SCVTF` decode fixes npm. TmpFs now supports writable `MAP_SHARED` and mode-0 `fallocate`, which the unmodified Go linker needs for its output under `/tmp`. StoreFs adds mode-0 `fallocate` but its shared mappings stay read-only, as do HostFs mappings. See [the decision](page-cache.md) and [the rerun](#writable-tmpfs-and-node-rerun).

**v1 stays on Alpine packages and musl/static releases.** No glibc root for now ([decisions](decisions.md)). The follow-up fixed the separate Go TLS timeout: cold downloads now pass. The original measurements below remain as a baseline. The [copy-out and StoreFs follow-up](step8-copyout-store.md) removes avoidable syscall stops and the clean-reopen object scan without adding shared mappings.

## Reference and inputs

Measured on Apple M4 / Darwin 27.0.0, 16 KiB host pages, 4 KiB pi-linux guest pages. The reference is the aarch64 Linux `6.8.0-117-generic` VM on the same Mac, pinned Docker Alpine image `alpine@sha256:f59abe656b692d901e184be3445e084786602108599d2a51d229c0f5a48c71bf` and an Alpine 3.24.4 minirootfs (SHA-256 `4b14c18f7e90a063b61462ea1462a5732c154bf6adad594974fe6487cd98a8de`). The Mac side runs the production translator over writable StoreFs, with 4 guest CPUs and a 312 MiB pool. The VM container is limited to 4 CPUs during the probe; this is not a phone benchmark. The Rust 889 MiB run is a Mac cap comparison, not a run on the S24.

All three offline `apk add` commands passed on both sides from the same signed indexes and package bytes. The roots already had `gcompat` 1.1.0-r4 and Alpine's GCC/C++ runtime libraries for the GNU comparison. Installed packages were `nodejs` 24.22.3-r0 / `npm` 11.12.1-r0 (81.2 MiB, 35 packages total); `go` 1.26.11-r0 (347.6 MiB, 34); `rust` / `cargo` 1.96.1-r0 (551.4 MiB, 49). These sizes are disk, not pool use. One early Node install had missing APKs in the staging tar; it is not a guest incompatibility and is excluded from the comparison.

| Artifact | SHA-256 of the downloaded bytes |
| --- | --- |
| [gh 2.83.2, linux arm64](https://github.com/cli/cli/releases/download/v2.83.2/gh_2.83.2_linux_arm64.tar.gz) | `b1a0c0a0fcf18524e36996caddc92a062355ed014defc836203fe20fba75a38e` |
| [ripgrep 15.2.0, aarch64 musl](https://github.com/BurntSushi/ripgrep/releases/download/15.2.0/ripgrep-15.2.0-aarch64-unknown-linux-musl.tar.gz) | `800b1e7206afe799dfb5a6901f23147cfaabe0e52210538100f61e86e1740915` |
| [uv 0.9.16, aarch64 musl](https://github.com/astral-sh/uv/releases/download/0.9.16/uv-aarch64-unknown-linux-musl.tar.gz) | `cb6730e083f17b38aea88c2bdfc3d4c834a832444087d30d7914bd460ae15b79` |
| [uv 0.9.16, aarch64 GNU](https://github.com/astral-sh/uv/releases/download/0.9.16/uv-aarch64-unknown-linux-gnu.tar.gz) | `a8e9e3f7e621e212d9663ea28827bd8fb9ec11c453ae88d520b48e969e9ff5db` |
| [jq 1.8.1, linux arm64](https://github.com/jqlang/jq/releases/download/jq-1.8.1/jq-linux-arm64) | `6bc62f25981328edd3cfcfe6fe51b073f2d7e7710d7ef7fcdac28d4e384fc3d4` |
| [Node.js v24.11.1, linux arm64](https://nodejs.org/download/release/v24.11.1/node-v24.11.1-linux-arm64.tar.xz) | `6b0863fb9f627bf4a6c5948dce1de4398174a2e05dbe717503d828e211ca01f0` |

Both sides ran identical extracted binaries. `gh`, `rg`, musl `uv`, and this `jq` ELF are static. The GNU `uv` and upstream Node ELFs request `/lib/ld-linux-aarch64.so.1`. A separate curl check downloaded the official `jq` URL inside both Alpine roots, checked its SHA-256 with BusyBox, and ran it; both printed `jq.download: OK` and `42`.

## First failures and what changed

| Check | First blocker (reached after successful setup) | Fix or disposition |
| --- | --- | --- |
| Alpine `node -e` | `SIGILL` on scalar `FCVTZS s` (`0x5ea1b800`), then `mmap(PROT_NONE, MAP_ANON\|MAP_PRIVATE\|MAP_NORESERVE)` returned `EINVAL` at the Oilpan GC table reservation, not pool OOM | Decode the scalar conversion and shift; accept `MAP_NORESERVE`, since guest reservations do not allocate frames until touched. `node -e` prints `6` on both sides. |
| V8 optimize/deoptimize | Missing vector comparisons and `ORN`; some optimizers also hit `sched_getparam` (`ENOSYS`) via `pthread_getschedparam` | SIMD leaves and read-only default scheduling queries. `--trace-opt --trace-deopt` on both sides shows two TurboFan compilations of `sum`, with an eager `wrong map` deopt between them. |
| `npm install` | Same startup blockers, then `uv_set_process_title` gave musl `memset` an end 16 bytes **before** its buffer start. The current blocker after fixing argv and the SIMD misses is `new Intl.Collator('en')`: ICU's `mmap(PROT_READ, MAP_SHARED)` of `/usr/share/icu/78.1/icudt78l.dat` (3,021,952 bytes) succeeds natively and returns `EINVAL` on the Mac. | Place argv/env strings in ascending address order, as Linux does. After that fix and decoder fixes, npm reaches ICU and reports `RangeError: Internal error. Icu error.` Do not replace the collation behavior or bypass the npm workload. |
| `npm test` | No packages after the failed install. | Stage the VM-installed `node_modules` and lockfile on both sides and test independently. A pass is not npm install parity. |
| Go build/test | `MAP_SHARED` writable telemetry mapping returns `EINVAL` and falls back; the first fatal divergence is read-only `MAP_SHARED` of an import archive, followed by `could not import internal/goarch (invalid argument)`. | No merged workaround. VM-built program and test executable pass under pi-linux; that does not count as `go build` or `go test` parity. |
| Go module download | All three quiet cold Mac tries report `net/http: TLS handshake timeout` at `proxy.golang.org`; all three VM tries pass. An earlier Mac attempt hit the harness deadline. | A traced retry returned `200` for the module and checksum tiles, including the ZIP. No TLS root cause was isolated; the traced success does not establish cold parity. |
| Rust / Cargo | `cargo new` first hits `CMGT` (`0x0e243400`). `cargo build`/`test` next hit `socketpair(AF_UNIX, SOCK_SEQPACKET\|SOCK_CLOEXEC)` → `ESOCKTNOSUPPORT` before executing rustc. | Add packet boundaries and connected EOF to the existing unnamed pair implementation; no named Unix sockets or ancillary fd passing. After several baseline SIMD leaves for cargo, LLVM and the test executable, build prints `rust: 42`, test passes `adds_inputs`, and the `itoa` 1.0.15 build prints `itoa: 42`. |
| `gh` | `UADDLV` (`0x2e303800`), then `MRS ID_AA64ISAR0_EL1` | After `UADDLV`, the missing `/proc/self/auxv` made Go's CPU fallback assume the claimed Linux version emulated ID registers. Expose the saved guest exec auxv; no new hardware capabilities. `gh --version` matches. |
| `rg` | `CMLT #0` (`0x0e20a920`), then `CMGE #0` and `ADDV h` | Decoder leaves. Same matching line (`1:alpha 42`). |
| musl `uv` | `CMLT #0` (`0x0e20a800`), then `UMINV` and immediate `ORR` | Decoder leaves. `uv --version` matches. |
| `jq` | `UMAXP` (`0x6e22a445`) then `UMINP`; `set_robust_list` and `rseq` fallbacks were nonfatal | Decoder leaves. Same result (`42`). |
| GNU `uv` / upstream Node, bare Alpine | Missing ELF interpreter; BusyBox prints `not found` even though the files are present | Same failure on VM and Mac. |
| GNU `uv` / upstream Node, with `gcompat` **and** libgcc/libstdc++ | `__res_init` (uv), `fcntl64` (Node) unresolved | Same first missing symbols on VM and Mac. With `gcompat` alone the shared GCC/C++ runtime libraries are also missing. Do not patch the binaries or claim general GNU compatibility. |

### Go threads and memory

Run the same VM-built test ELF on both sides: `TestLoopback` passes (goroutine, channel and TCP HTTP); `TestAsyncPreemption` passes with `GOMAXPROCS=1`, a call-free loop, and a waiting goroutine. The separate native and Mac traces each have five `clone` calls and respectively four and three `tgkill(...SIGURG...)` calls in that sample. Counts vary with scheduling. The Mac trace accepts two 512 MiB `PROT_NONE` reservations, and declines to place the heap at out-of-range hints such as `0x1e9600000000`: the addresses returned are in the guest's 39-bit range, and the runtime falls back. A reservation is not a committed frame and the 312 MiB cap did not block startup. See [references.md](references.md#step-8-guest-jits-and-go-preemption) for the FEX and Box64 comparison.

### Rust memory limits

Cold-target profile runs with pool audit enabled succeeded at both caps, including clearing the crate registry cache and downloading `itoa` again. Pool peaks (312 MiB cap / 889 MiB cap): build **120.41 / 120.35 MiB**, test **131.61 / 131.63 MiB**, and crate build **133.54 / 133.58 MiB**. The peak is under half of the emulator budget and about 15% of the S24 budget. This does not size a large Rust workspace or include translator arenas in the pool.

## Timing and profiles

These are the original probe measurements, before the live-cache and writable TmpFs work. Wall times below are medians of **three paired runs on the quiet Mac**. The driver ran the VM and Mac commands serially, checked `adb devices` before, between, and after them, and resumed after two emulator appearances. In-progress pairs at those interruptions were discarded. Mac wall time includes C ABI open, command and close/checkpoint; VM time includes `chroot` and the command, not Docker RPC. Cache reset and staging are outside the timed commands. Network cases use live endpoints and include download time. No speed ratio is shown for a failing check. The VM has no pi-linux pool, translated code or lease stops.

| Check | Exit VM / Mac | Wall VM / Mac (s) | Mac ÷ VM | Mac pool / code MiB | Mac mm / CODE stops |
| --- | --- | ---: | ---: | ---: | ---: |
| `apk add nodejs npm` | 0 / 0 | 0.420 / 2.177 | 5.19× | 50.54 / 6.83 | 1 / 0 |
| `node -e` | 0 / 0 | 0.046 / 0.518 | 11.32× | 29.24 / 19.06 | 5,269 / 7 |
| V8 optimize/deoptimize | 0 / 0 | 0.029 / 0.507 | 17.45× | 34.21 / 19.21 | 5,691 / 16 |
| `npm install` | 0 / 1 | 0.441 / 5.513 | — | 54.88 / 22.97 | 30,202 / 435 |
| `npm test` (staged deps) | 0 / 0 | 0.168 / 16.280 | 96.79× | 69.27 / 28.27 | 1,025,108 / 463 |
| `apk add go` | 0 / 0 | 1.303 / 6.182 | 4.74× | 49.96 / 3.83 | 0 / 0 |
| `go version` | 0 / 0 | 0.0052 / 0.559 | 106.99× | 8.08 / 4.66 | 235 / 0 |
| `go build` + run | 0 / 1 | 4.394 / 10.465 | — | 88.09 / 77.79 | 528,918 / 0 |
| `go test` | 0 / 1 | 5.267 / 10.703 | — | 106.54 / 81.63 | 615,925 / 0 |
| `go mod download` | 0 / 1 | 0.291 / 15.899 | — | 14.05 / 10.79 | 767 / 0 |
| VM-built Go HTTP program | 0 / 0 | 0.0039 / 0.063 | 16.08× | 4.58 / 4.11 | 421 / 0 |
| VM-built Go tests | 0 / 0 | 0.038 / 0.129 | 3.43× | 5.42 / 4.80 | 555 / 0 |
| `apk add rust cargo` | 0 / 0 | 1.783 / 5.602 | 3.14× | 49.32 / 3.83 | 0 / 0 |
| Rust and Cargo versions | 0 / 0 | 0.030 / 0.258 | 8.60× | 40.08 / 21.52 | 42 / 0 |
| `cargo new` | 0 / 0 | 0.011 / 0.182 | 16.37× | 13.00 / 7.90 | 10 / 0 |
| `cargo build` + run | 0 / 0 | 0.160 / 2.873 | 17.95× | 120.36 / 47.80 | 88,281 / 0 |
| `cargo test` | 0 / 0 | 0.183 / 4.242 | 23.20× | 131.71 / 46.79 | 165,007 / 0 |
| Cold `itoa` build + run | 0 / 0 | 0.904 / 4.622 | 5.12× | 133.42 / 57.18 | 135,604 / 0 |
| `gh --version` | 0 / 0 | 0.034 / 0.261 | 7.61× | 31.48 / 20.30 | 2,388 / 0 |
| `rg` musl search | 0 / 0 | 0.0013 / 0.031 | 23.26× | 2.43 / 2.91 | 0 / 0 |
| `uv --version` (musl) | 0 / 0 | 0.0039 / 0.077 | 19.70× | 5.23 / 13.48 | 0 / 0 |
| `jq` filter | 0 / 0 | 0.0015 / 0.129 | 85.94× | 1.84 / 1.60 | 0 / 0 |
| HTTPS download + hash + jq | 0 / 0 | 0.789 / 0.949 | 1.20× | 7.16 / 9.74 | 0 / 0 |
| GNU uv (bare Alpine) | 127 / 127 | 0.0017 / 0.053 | — | 0.56 / 0.50 | 0 / 0 |
| GNU uv (gcompat) | 127 / 127 | 0.0035 / 0.146 | — | 4.58 / 0.74 | 0 / 0 |
| Upstream Node (bare Alpine) | 127 / 127 | 0.0007 / 0.059 | — | 0.56 / 0.50 | 0 / 0 |
| Upstream Node (gcompat) | 127 / 127 | 0.0024 / 0.146 | — | 3.02 / 0.73 | 0 / 0 |

The raw timing transcripts and emulator checks are in `build/step8/quiet-312/`.

Profile from one matched run per command: pool peak is committed guest frames (including tables and cached file frames), not virtual address space or RSS. Code is peak instance-wide emitted host code: live and idle arenas included, fork-shared arenas counted once, fixed metadata excluded. A CODE **prepare** event is first translation of a writable executable page (revoke W); a CODE **write** event is a write fault on an already tracked page (invalidate code). The stop count is the subset that ran the multi-task stop protocol. This does not count `mprotect`, unrelated COW/copy-outs, or general cache-full stops as code writes.

| Node workload | CODE prepare / write | CODE stops | Stop total / max | Drain total |
| --- | ---: | ---: | ---: | ---: |
| `node -e` | 5 / 2 | 7 | 0.136 / 0.062 ms | 0.035 ms |
| V8 optimize/deoptimize | 10 / 6 | 16 | 0.358 / 0.081 ms | 0.059 ms |
| `npm install` (fails at ICU) | 286 / 149 | 435 | 11.185 / 0.134 ms | 3.682 ms |
| `npm test` (VM-installed deps) | 326 / 137 | 463 | 14.129 / 2.682 ms | 7.437 ms |

V8's code-writing stops are not the main cost in these samples. In `npm test`, all stops together numbered 1,025,108, with 77,794 kicking a runner. Aggregate drain was 6.50 s in a 19.10 s **profiled** run (sums may overlap across address spaces); CODE-write/prepare drain was 7.44 ms of that sum. The sampler also attributed 2.98 s to translation. This points to broader stop/translation costs, not a case for per-page JIT invalidation based on this test alone. The workload reached 11 live tasks in one Node process; the standalone JIT reached 7. The prebuilt Go test reached 6 live tasks in one process, and build/test failure samples reached 10. Evidence: `build/step8/profile-312/`, `profile-summary.tsv`, `v8-opt.*.out`, `go.prebuilt.*.strace` and `rust-cold/`.

## Follow-up

### Before implementation: where read-only shared file mappings stopped

`OpenNode::{read_at,write_at}` dispatch StoreFs descriptor I/O to [`fs/store/data.rs`](../kernel/src/fs/store/data.rs): `FileExt::read_at` and `write_at` on the backing object, plus journal updates on writes. `StoreFs::map_file` instead gives the fault path a file handle; [`PageTable::ensure_file`](../kernel/src/mm/pt.rs) copies file bytes into independent guest pool frames keyed by device, inode, revision/size and page offset. A completed descriptor write does not update existing frames. Removing the mmap flag check would therefore expose stale bytes. See [gVisor's mapping and backing split](references.md#step-8-follow-up-shared-file-mappings).

The minimum design work is stable shared backing keyed by file identity and offset, used by mapping faults and descriptor I/O. Define how write-through publishes the exact bytes written to resident frames without changing StoreFs journal ordering, including short writes, append, sparse extension and shrink/EOF. Retain inode/frame references across fork and unlink and define when mappings must be invalidated; do not evict a live mapping's frame. The existing revision-keyed private/ELF cache can remain separate so descriptor writes do not change bytes under translated private code. Keep writable file mappings and adding write with `mprotect` rejected, as well as exec on all shared mappings. A first gate should compare an already-faulted mapping with `read()` after `pwrite()` through another fd, across a page boundary and across fork.

This was the baseline before the live cache: `npm install` failed at ICU collation, `go build`/`go test` failed importing archives, and `npm test` with staged dependencies passed. The results below supersede the first two failures.

### Stop causes and additive VM changes

These are matched **profiled** reruns, not quiet speed measurements. Each `wait4` or `epoll_pwait` retry is a separate potential stop, not a separate application call. Aggregated drain can overlap across address spaces. The largest causes in the pre-change run:

| Cause | `npm test`: stops / drain | `go build`: stops / drain |
| --- | ---: | ---: |
| `epoll_pwait` | 1,054,339 / 6.741 s | 90,905 / 0.647 s |
| `wait4` | 2 / <0.001 s | 266,392 / 1.370 s |
| `clock_gettime` | 6,182 / 0.029 s | 112,848 / 7.935 s |
| `munmap`, `mremap` | 7,416 + 6,144 | 4 + 0 |
| Write faults, CODE prepare | 1,845 + 340 | 160 + 0 |
| Additive `brk`, `mprotect`, `mmap` | 7 + 36 + 0 / 0.209 ms | 0 |

`brk` growth, queries and same-page changes no longer stop sibling leases; shrinking across a page still does. Non-fixed non-executable `mmap` already skipped the stop; a fixed mapping in a hole and a new executable mapping in an unshared arena can now skip it too. A validity check and the syscall's VMA edits are under the same kernel lock. Widening `mprotect` leaves the PTEs alone (including a concurrent CODE mark); downgrades, replacement mappings and changes requiring shared-arena detach still stop. Unchanged PTEs demand-upgrade on the next access. This does not change the conservative rule for syscall outputs that can break COW or write to code.

| Profiled check | All stops before → after additive change | Stops with a runner | Drain sum | Result |
| --- | ---: | ---: | ---: | --- |
| `npm test` (staged deps) | 1,077,835 → 925,013 | 80,511 → 76,204 | 6.820 → 5.839 s | pass both |
| `go build` | 490,123 → 465,066 | 110,045 → 96,245 | 10.632 → 9.499 s | fail both at shared map |

Only 43 baseline npm stops (under 0.005%) were on the newly skippable paths, and none of the Go build stops were. The much larger total-count deltas are retry/scheduling variation, not a speedup attributable to this patch. The main opportunity is avoiding the stop before a wait that does not copy anything out, or before a copy-out that provably needs neither COW nor code invalidation. Not changed here.

### Go startup breakdown

Guest version is `go1.26.11 linux/arm64`; `go1.27.0 darwin/arm64` is the Mac's own toolchain, not the timed binary. The ~0.13 s row is the VM-built Linux test ELF running both the HTTP and preemption tests. The breakdown below is five profiled Mac samples after the additive change. `open` / `command` (spawn through wait) / `close` are direct wall measurements. Translation is sampled inside the command; “other command” is the remainder, including stop-related time. Stop elapsed and drain are separate sums, not additional wall buckets. Phase medians are taken independently.

| Check | Open | Command: translation / other | Close | Total | Stops: count / elapsed / drain |
| --- | ---: | ---: | ---: | ---: | ---: |
| `go version` | 156.9 ms | 16.8 / 14.0 ms | 232.4 ms | 474.9 ms | 235 / 1.8 ms / 1.5 ms |
| VM-built Go tests | 8.1 ms | 16.3 / 74.9 ms | 22.9 ms | 120.4 ms | 600 / 7.4 ms / 5.2 ms |

The toolchain store dominates `go version` end-to-end. [`StoreFs::open`](../kernel/src/fs/store/mod.rs) walks objects on recovery and [`recover_objects`](../kernel/src/fs/store/data.rs) marks them all dirty; close syncs those objects before its checkpoint. The prebuilt tests use a smaller store and the command does actual work, including the deliberate 20 ms sleep in the preemption fixture. No per-file translation-cache design follows from this measurement.

Three quiet, unprofiled pairs after both changes give **3.2 / 482.5 ms** (VM / Mac) for `go version` and **51.6 / 123.3 ms** for the VM-built tests. Mac open / command / close medians were **163.2 / 29.9 / 225.1 ms** and **9.9 / 89.8 / 22.3 ms**, respectively. Two quiet `npm test` pairs passed at **0.194 / 16.939 s**; the emulator interrupted the third pair, which was discarded. This is consistent with the old npm result, not evidence of a speedup.

### Go module download: a missed INET wakeup

The same Alpine [`tls.go`](../tests/step8/tls.go) ELF opened a new connection to the exact public `.info` URL from the failing cold download. Before the fix native completed all three TLS handshakes; the guest connected by TCP on all three, then timed out in TLS. The local control used a verified temporary CA on each host, TCP loopback and TLS 1.3/h2. Native answered; pi-linux only finished about 10 seconds after TLS started. That reproduced the stall without public DNS or routing.

`epoll_pwait` requested a periodic rescan for inherited host descriptors but not for `Fd::Inet`. Once Go parked waiting for an incoming TLS record, receipt by the host socket could not wake the guest kernel; another guest event such as a deadline had to drive the next poll. Epoll now uses the same host-descriptor classification and bounded recheck as `ppoll`/`pselect`. The focused regression went red on an idle INET watch, then green; a virtual pipe still uses event-driven blocking. The local guest completed TLS within 15 ms from request start, and three public requests passed. Three cold `go mod download` runs on each side (empty module and checksum caches, checksum verification on) succeeded with matching module/`go.mod` sums. A separate quiet trio passed at a median **0.203 / 1.002 s** (VM / Mac, including open/close on Mac). The earlier timeout row remains historical.

Evidence: `build/step8/followup/{baseline,additive,quiet}/`, `build/step8/tls/` and `build/step8/followup-tls-check.log`. To reprofile staged roots, run `bash scripts/step8-followup.sh build/step8 NEW_LABEL`.

## Shared mapping results

This section records the first, **read-only** implementation and its remaining blockers. The [writable TmpFs and Node rerun](#writable-tmpfs-and-node-rerun) is current.

The same `tests/step8-shared-map.c` ELF passed on StoreFs, `/tmp`, and native Alpine (the native runs exclude the intentional deviations); `make check` also covers a HostFs alias and a memfd. The guest fixture went red at `mmap` before the syscall gate. Rust tests cover frame sharing and reclaim, the distinct EOF fault, deterministic StoreFs and TmpFs write/truncate models, a real failed journal write, and the StoreFs inode pin across unlink, sync, fork and a first fault. The shared-map guest cases cover permissions, fork, append, sparse writes, shrink/regrow, and 1,000 shrinks while another process and a thread read.

HostFs reuses the lazy snapshot cache (U3). In a two-page Mac probe through the existing HostFs `MAP_PRIVATE` path, the guest touched page 0 (`A`), the host overwrote both pages with `B`, and the same mapping then returned `AB`. An edit can show on a first fault, not on a resident frame. This is not a whole-file snapshot; see [the deviation](page-cache.md#deviations-from-linux-this-design-adds-or-keeps).

The traced cold native build confirms `/tmp/go-build…/bNNN/_pkg_.a` imports are read-only shared. The 312 MiB Mac runs reach compilation and hit `ENOMEM` on write faults; compiler workers are killed. The 889 MiB runs got past that point and failed at the linker. In a separate VM trace with `/step8/go/probe` removed, the linker calls `fallocate` (mode 0), `ftruncate` and writable `MAP_SHARED` on `…/exe/a.out`, then grows and remaps it. [Go’s linker source](https://go.googlesource.com/go/+/refs/tags/go1.26.11/src/cmd/link/internal/ld/outbuf_mmap.go) tolerates a filesystem that reports allocation not supported, but not a failed output mapping. The paired driver now removes the previous output on both arms; clearing `GOCACHE` alone is not proof of a fresh link.

These are **single profiled pairs**, not quiet timings. The implementation stopped at the linker decision before the quiet series. The 889 MiB samples may overlap this task’s BusyBox/crash checks; overlap with the parallel translator work was not ruled out. The Mac time includes open and close. All Go live pages at peak were TmpFs frames. The pool totals include the file data and other committed pool frames, not translator arenas or host RSS.

| Workload (pool cap) | Exit VM / Mac | Profiled wall VM / Mac (s) | Mac pool peak (MiB) | Distinct live pages mapped at peak | Mac first blocker |
| --- | --- | ---: | ---: | ---: | --- |
| `npm install` (312 MiB) | 0 / 132 | 0.486 / 7.694 | 62.61 | not recorded before live counters | Node `SIGILL`: `scvtf v30.2d, v30.2d` (`0x4e61dbde`, `/usr/bin/node+0xd16474`) |
| `go build` + run (312 MiB) | 0 / 1 | 4.139 / 37.275 | 312.00 | 279 | pool OOM during compile |
| `go test` (312 MiB) | 0 / 1 | 5.275 / 45.737 | 312.00 | 363 | pool OOM during compile |
| `go build` + run (889 MiB) | 0 / 1 | 4.262 / 48.512 | 329.96 | 15,379 (60.07 MiB) | linker `fallocate` → `ENOSYS` |
| `go test` (889 MiB) | 0 / 1 | 7.887 / 88.973 | 365.55 | 16,594 (64.82 MiB) | linker `fallocate` → `ENOSYS` |

Both Go profiles at both caps counted zero StoreFs fills and bytes published, and zero TmpFs hole fills: the touched archive pages had already been populated by file writes. The 312 MiB runs do not measure a complete build; the live pages are only part of the pool use, not evidence that eviction of mapped pages alone would fix the cap. No decoder changes were made for the npm failure.

BusyBox hit the same 13 unique failures and exit 1 on both arms of the unchanged upstream testsuite driver. The shared crash workload passed 300/300 `SIGKILL` trials: the child closed every descriptor and first faulted a durably unlinked inode through its mapping; the host verified that object existed after the kill and was gone after successful `fsck`. Every run reported two reclaimed orphans, no journal tail, no torn or missing live objects. Its unkilled control also reaped the object after the final mapping disappeared. The unchanged APK kill driver passed 1,000/1,000: 761 needed no object cleanup and 239 reclaimed one object; none reported a journal tail, torn files, or missing files. The shared workload adds no recovery class, just a second orphan to reap. Evidence: `build/step8/live-busybox/`, `build/step8/live-kills/{shared,control}/`.

Evidence: `build/step8/live-native/` (including `go.link.strace`), `live-npm-gate/`, `live-go-gate/`, and `live-profile-889/`. Use `PL_MEMORY_PROFILE_SUMMARY=1` with `STEP8_MODE=profile` for just pool and live-frame totals in the `.mem` files.

## Writable TmpFs and Node rerun

The vector `SCVTF` T1 cases failed against the previous decoder and now pass for `.2s`, `.4s`, and `.2d`. npm installed the same three packages. The lockfile, installed regular-file hashes and symlink targets matched between the two roots. Go at 889 MiB produced matching build/program output and passed `TestLoopback` and `TestAsyncPreemption` on both sides. No packages or toolchain flags were changed.

The same freestanding fixture passed for writable TmpFs mappings and `memfd` on both arms, and for mode-0 allocation on both file backends. The pi-linux-only assertions cover U1, no write promotion on regrowth, fresh private snapshots after mapped stores, execution refusal, and the audit that no remaining mappings pin orphan pages. A Rust test exhausts TmpFs during `fallocate` and verifies that the failed reservation leaves size, data and frame ownership unchanged. `make check`: 56 Rust tests, 1,024 native SIMD comparisons, guest fixtures and Android cross-build.

Pool figures are separate profiled samples, not the timing runs. The 312 MiB Go attempts fail in the compiler at the pool limit; their live-page counts are **not** requirements for a successful build. An 889 MiB run is a Mac cap comparison, not a phone measurement.

| Workload | Cap (MiB) | Exit VM / Mac | Mac pool peak (MiB) | Peak distinct mapped file pages |
| --- | ---: | --- | ---: | ---: |
| `npm install` | 312 | 0 / 0 | 65.31 | 64 StoreFs |
| `go build` + run | 312 | 0 / 1 | 312.00 | 62 TmpFs |
| `go test` | 312 | 0 / 1 | 312.00 | 60 TmpFs |
| `go build` + run | 889 | 0 / 0 | 330.75 | 18,453 TmpFs (72.08 MiB) |
| `go test` | 889 | 0 / 0 | 395.34 | 20,191 TmpFs (78.87 MiB) |

The npm run filled 64 StoreFs frames and published zero bytes. Neither Go run filled StoreFs frames or faulted TmpFs holes; the mapped pages already had backing frames. Evidence: `build/step8/writable-profile-312/`, `writable-go-889/`, `writable-npm-content/`, `writable-native-fixture.out`, and `writable-make-check.log`.

Three serial, unprofiled pairs per row in the timing driver’s quiet mode. No Android emulator was detected and no translator benchmark was observed. These are **not isolated timings**: a pre-existing libc-test container in the same VM was active before and after the series (81% and 71% of one CPU at the two checkpoints). All 12 pairs exited 0 on both sides; stdout matched after normalizing reported durations. Go used a cold build cache and a fresh output; Cargo used a cold target. Mac time includes open and close.

| Workload | Mac cap (MiB) | Median VM / Mac (s) | Mac ÷ VM |
| --- | ---: | ---: | ---: |
| `npm install` | 312 | 0.370 / 8.621 | 23.31× |
| `go build` + run | 889 | 4.457 / 39.734 | 8.92× |
| `go test` | 889 | 5.394 / 48.270 | 8.95× |
| `cargo build` + run | 312 | 0.176 / 1.553 | 8.80× |

Evidence: `build/step8/writable-quiet-{312,889}/` and `build/step8/writable-timing-host.txt`.

## How to rerun

`make check` passed on the final implementation (36 Rust tests, native instruction oracle, guest/C ABI fixtures, and Android cross-build). No Step 8 workload ran on the S24 or in the Android emulator.

Use [`tests/step8/probe.sh`](../tests/step8/probe.sh) on both roots. As in [`scripts/step7-vm.sh`](../scripts/step7-vm.sh), use the signed `main`/`community` index snapshot and one copy of the APK bytes per package; point both roots' `/step8-repo/repositories` at `/step8-repo/main` and `/step8-repo/community`. This run's URLs, APK checksums, and index archives are saved in `build/step8/`. Seed `/step8` with the fixture files and the five official binaries plus the second uv build (`bin/gh`, `bin/rg`, `bin/jq`, `bin/node`, `bin/uv-musl`, `bin/uv-gnu`). Supply `/dev` and `/proc` in the native chroots. Stage the bare variant before installing `gcompat libgcc libgcc-static libstdc++`; install npm/Node, Go, and Rust/Cargo in their own roots. Compile `/step8/go-probe` and `/step8/go-probe.test` with `CGO_ENABLED=0` on the VM and stage the same ELFs on both sides. Run native `npm install` once and archive `node_modules` and `package-lock.json` from `/step8/js` into `/step8/npm-deps.tar` on both Node roots. The paired driver restores that archive before `npm test`, outside the measured command.

```sh
make check
cc -std=c11 -Wall -Wextra -Werror -Iinclude tests/step8/run.c build/libpilinux.dylib \
  -Wl,-rpath,@executable_path/.. -o build/step8/run
STEP8_MODE=profile STEP8_REPS=1 bash scripts/step8-pairs.sh build/step8
# After adb devices shows no emulator; the script checks each pair too.
bash scripts/step8-pairs.sh build/step8
```

The paired driver uses `build/step8/{bare,node,go,rust,download}-full`, `go-runtime/store`, and `full-staged` (before adding any toolchain, after the compatibility packages). In the pinned Docker container `pi-linux-step8` bind `build/step8` to `/out`; use `/offline-{bare,node,go,rust,download}` for the native roots. Build [`native-time.c`](../tests/step8/native-time.c) with `cc -O2 -static` inside the Alpine Rust root and copy it to `/out/timer`; copy [`prepare-install-vm.sh`](../tests/step8/prepare-install-vm.sh) to `/out`. The VM Go variant stages `strace` for the separate signal trace, not for timed commands. The download test has Alpine curl 8.23.0-r0 in both roots.

## Works / works slowly / fails

For this probe, “works slowly” means a passing check taking more than 1 s **and** more than 5× VM time. This is a reporting cutoff, not a v1 or S24 budget. For quick CLI smokes, absolute launch time matters more than the ratio against a 1–4 ms native command.

| Works / works slowly / fails | Workload | Smallest next step |
| --- | --- | --- |
| Works | Alpine Node `-e` and V8 JIT; `apk add go`; VM-built Go HTTP and SIGURG tests; `apk add rust cargo`, `cargo new`; static `gh`, musl `rg`/`uv`, static `jq`; in-guest download/hash/execute of `jq` | No compatibility changes for these samples. This says nothing about untested CLI subcommands. |
| Works slowly | `apk add nodejs npm` (2.18 s); staged `npm test` (4.715 s); Rust build/test (1.553/2.188 s) and cold crate build (4.62 s) | `npm test` and `cargo test` use the [post-copy-out quiet medians](step8-copyout-store.md#quiet-timing); `cargo build` is from the current rerun. The cold crate result was not rerun. |
| Works slowly | `npm install` (8.621 s; 2.960 s since [code is invalidated by guest page](perf-results.md#follow-up-code-invalidation-by-guest-page)); `go build` and `go test` at 889 MiB (39.734/48.270 s) | See the [latest timings and the VM overlap](#writable-tmpfs-and-node-rerun). |
| Fails at the 312 MiB cap | `go build`, `go test` | Compiler workers hit the pool limit. Both pass at 889 MiB; no default pool or eviction change was made. |
| Works after follow-up | Cold `go mod download` | INET watches now use the existing bounded host-readiness retry. Three cold downloads on each side matched. |
| Fails on both sides | GNU `uv`, official Node tarball (bare and with `gcompat`) | Use musl uv and Alpine Node. No glibc root in v1. |
